use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/mlabsnz2022/muzjetter/releases/latest";
pub const GITHUB_RELEASES_PAGE_URL: &str =
    "https://github.com/mlabsnz2022/muzjetter/releases/latest";
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const MIN_VALID_EXE_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub release_url: String,
    pub release_notes: String,
    pub exe_download_url: String,
    pub exe_size_bytes: u64,
    pub sha256sums_url: Option<String>,
}

#[derive(Debug, Clone)]
pub enum UpdateCheckOutcome {
    UpToDate { current_version: String },
    UpdateAvailable(UpdateInfo),
}

/// Parses a semantic version string such as `"v1.0.7"`, `"1.2.3"`, or `"v1.2.0-rc1"` into `(major, minor, patch)`.
pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let trimmed = tag.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns `true` when `latest` parses to a strictly greater semver than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Extracts the expected lowercase SHA-256 hex digest for `asset_name` from a `SHA256SUMS.txt` file.
pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim().to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    for raw_line in sums_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let rest = parts.next()?;
        let fname = rest.trim_start_matches('*');
        let base = Path::new(fname)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(fname)
            .to_ascii_lowercase();
        if base != target {
            continue;
        }
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Computes the lowercase hexadecimal SHA-256 digest of a file on disk.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("Failed to open file for SHA-256 check: {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

/// Checks whether the directory holding `muzjetter.exe` allows writing/renaming update files.
pub fn can_self_update_in_dir(exe_dir: &Path) -> bool {
    let probe = exe_dir.join(".muzjetter-update-probe.tmp");
    match File::create(&probe) {
        Ok(f) => {
            drop(f);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os: OsString = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn verify_pe_magic(path: &Path) -> Result<()> {
    let mut file = File::open(path)
        .with_context(|| format!("Cannot read staged executable: {}", path.display()))?;
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)
        .with_context(|| format!("Staged executable is too small: {}", path.display()))?;
    if &magic != b"MZ" {
        return Err(anyhow!(
            "Downloaded file is not a valid Windows executable (missing MZ header)"
        ));
    }
    Ok(())
}

/// Atomically swaps `current_exe` with `staged_new_exe` via `current_exe.old`, rolling back on failure.
pub fn swap_executable_atomic(current_exe: &Path, staged_new_exe: &Path) -> Result<()> {
    if !staged_new_exe.is_file() {
        return Err(anyhow!(
            "Staged executable not found at {}",
            staged_new_exe.display()
        ));
    }
    verify_pe_magic(staged_new_exe)?;

    let old_exe = append_suffix(current_exe, ".old");
    if old_exe.exists() {
        fs::remove_file(&old_exe).with_context(|| {
            format!(
                "Could not remove previous backup executable at {}",
                old_exe.display()
            )
        })?;
    }

    fs::rename(current_exe, &old_exe).with_context(|| {
        format!(
            "Failed to stage running executable {} to {}",
            current_exe.display(),
            old_exe.display()
        )
    })?;

    if let Err(err) = fs::rename(staged_new_exe, current_exe) {
        let _ = fs::rename(&old_exe, current_exe);
        return Err(err).with_context(|| {
            format!(
                "Failed to move new executable into place at {} (rolled back)",
                current_exe.display()
            )
        });
    }

    Ok(())
}

/// Silently removes leftover `<exe>.old` and `<exe>.new` files after an update restart.
pub fn cleanup_old_update_artifacts() {
    let Ok(current_exe) = std::env::current_exe() else {
        return;
    };
    let old_exe = append_suffix(&current_exe, ".old");
    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }
    let new_exe = append_suffix(&current_exe, ".new");
    if new_exe.exists() {
        let _ = fs::remove_file(&new_exe);
    }
}

/// Queries GitHub's latest release API and reports whether a newer version with `muzjetter.exe` is available.
pub fn check_latest_release(current_version: &str) -> Result<UpdateCheckOutcome> {
    let user_agent = format!("MuzJetter/{current_version}");
    let resp = ureq::get(GITHUB_LATEST_RELEASE_API)
        .set("User-Agent", &user_agent)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(8))
        .call()
        .context("Could not reach GitHub Releases")?;

    let body = resp
        .into_string()
        .context("Failed to read response from GitHub Releases")?;
    let json: serde_json::Value =
        serde_json::from_str(&body).context("Invalid JSON response from GitHub Releases")?;

    let tag_name = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("GitHub release response is missing tag_name"))?
        .to_string();

    if !is_newer_version(current_version, &tag_name) {
        return Ok(UpdateCheckOutcome::UpToDate {
            current_version: current_version.to_string(),
        });
    }

    let latest_version = tag_name.trim_start_matches(['v', 'V']).to_string();
    let release_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(GITHUB_RELEASES_PAGE_URL)
        .to_string();
    let release_notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("Latest release has no assets list"))?;

    let mut exe_download_url: Option<String> = None;
    let mut exe_size_bytes: u64 = 0;
    let mut sha256sums_url: Option<String> = None;

    for asset in assets {
        let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) else {
            continue;
        };
        if name.eq_ignore_ascii_case("muzjetter.exe") {
            exe_download_url = Some(url.to_string());
            exe_size_bytes = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        } else if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
            sha256sums_url = Some(url.to_string());
        }
    }

    let exe_download_url = exe_download_url.ok_or_else(|| {
        anyhow!("Latest release ({tag_name}) does not include a standalone muzjetter.exe asset")
    })?;

    Ok(UpdateCheckOutcome::UpdateAvailable(UpdateInfo {
        current_version: current_version.to_string(),
        latest_version,
        tag_name,
        release_url,
        release_notes,
        exe_download_url,
        exe_size_bytes,
        sha256sums_url,
    }))
}

/// Downloads the updated `muzjetter.exe`, verifies its SHA-256 against `SHA256SUMS.txt`,
/// and atomically swaps it into place for restart.
pub fn download_and_install_update<F>(
    info: &UpdateInfo,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, u64, &str),
{
    let current_exe = std::env::current_exe().context("Cannot resolve current executable path")?;
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| anyhow!("Cannot resolve parent folder of running executable"))?;

    if !can_self_update_in_dir(exe_dir) {
        return Err(anyhow!(
            "Cannot write to {} (folder may be read-only or protected). Download the update manually from GitHub Releases.",
            exe_dir.display()
        ));
    }

    let sums_url = info.sha256sums_url.as_deref().ok_or_else(|| {
        anyhow!(
            "Release {} is missing SHA256SUMS.txt; refusing unverified self-update. Download manually from GitHub Releases.",
            info.tag_name
        )
    })?;

    let user_agent = format!("MuzJetter/{CURRENT_APP_VERSION}");
    let sums_text = ureq::get(sums_url)
        .set("User-Agent", &user_agent)
        .timeout(Duration::from_secs(15))
        .call()
        .with_context(|| format!("Failed to fetch SHA256SUMS.txt from {sums_url}"))?
        .into_string()
        .context("Failed to read SHA256SUMS.txt response")?;

    let expected_hash = parse_sha256_for_asset(&sums_text, "muzjetter.exe").ok_or_else(|| {
        anyhow!("SHA256SUMS.txt does not contain a valid SHA-256 entry for muzjetter.exe")
    })?;

    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("Update cancelled by user"));
    }

    let staged_path = append_suffix(&current_exe, ".new");
    let _ = fs::remove_file(&staged_path);

    let dl_res = (|| -> Result<u64> {
        let resp = ureq::get(&info.exe_download_url)
            .set("User-Agent", &user_agent)
            .timeout(Duration::from_secs(120))
            .call()
            .with_context(|| {
                format!("Failed to download update from {}", info.exe_download_url)
            })?;

        let total_bytes = resp
            .header("Content-Length")
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(info.exe_size_bytes);

        let mut reader = resp.into_reader();
        let mut out = File::create(&staged_path).with_context(|| {
            format!(
                "Could not create staged update file at {}",
                staged_path.display()
            )
        })?;
        let mut buf = [0u8; 32 * 1024];
        let mut downloaded = 0u64;

        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(anyhow!("Update cancelled by user"));
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            downloaded += n as u64;
            on_progress(downloaded, total_bytes, "Downloading MuzJetter update…");
        }
        out.sync_all()?;
        Ok(downloaded)
    })();

    let downloaded = match dl_res {
        Ok(bytes) => bytes,
        Err(err) => {
            let _ = fs::remove_file(&staged_path);
            return Err(err);
        }
    };

    if downloaded < MIN_VALID_EXE_BYTES {
        let _ = fs::remove_file(&staged_path);
        return Err(anyhow!(
            "Downloaded file is unexpectedly small ({downloaded} bytes); aborting self-update"
        ));
    }

    if let Err(err) = verify_pe_magic(&staged_path) {
        let _ = fs::remove_file(&staged_path);
        return Err(err);
    }

    let actual_hash = match compute_file_sha256(&staged_path) {
        Ok(h) => h,
        Err(err) => {
            let _ = fs::remove_file(&staged_path);
            return Err(err);
        }
    };

    if actual_hash != expected_hash {
        let _ = fs::remove_file(&staged_path);
        return Err(anyhow!(
            "SHA-256 verification failed for downloaded update (expected {expected_hash}, got {actual_hash})"
        ));
    }

    if let Err(err) = swap_executable_atomic(&current_exe, &staged_path) {
        let _ = fs::remove_file(&staged_path);
        return Err(err);
    }

    Ok(current_exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(parse_semver("1.0.6"), Some((1, 0, 6)));
        assert_eq!(parse_semver("v1.0.7"), Some((1, 0, 7)));
        assert_eq!(parse_semver("V2.1"), Some((2, 1, 0)));
        assert_eq!(parse_semver("v1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("not-a-version"), None);

        assert!(is_newer_version("1.0.6", "v1.0.7"));
        assert!(is_newer_version("1.0.6", "1.1.0"));
        assert!(!is_newer_version("1.0.6", "v1.0.6"));
        assert!(!is_newer_version("1.0.6", "v1.0.5"));
    }

    #[test]
    fn sha256sums_parser_matches_asset_and_rejects_malformed_hashes() {
        let sums = "\
            0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  MuzJetter-v1.0.7-windows-x64.zip\n\
            AABBCCDDEEFF00112233445566778899AABBCCDDEEFF00112233445566778899 *dist/muzjetter.exe\n\
            deadbeef  corrupt.exe\n";

        assert_eq!(
            parse_sha256_for_asset(sums, "muzjetter.exe").as_deref(),
            Some("aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899")
        );
        assert_eq!(
            parse_sha256_for_asset(sums, "corrupt.exe"),
            None,
            "Short non-64-hex digests must be rejected"
        );
        assert_eq!(parse_sha256_for_asset(sums, "missing.exe"), None);
    }

    #[test]
    fn compute_file_sha256_matches_known_vector() {
        let tmp = tempfile::tempdir().unwrap();
        let file_path = tmp.path().join("abc.txt");
        fs::write(&file_path, b"abc").unwrap();

        let digest = compute_file_sha256(&file_path).unwrap();
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn swap_executable_atomic_replaces_target_and_validates_pe_header() {
        let tmp = tempfile::tempdir().unwrap();
        let current_exe = tmp.path().join("muzjetter.exe");
        let staged_new = tmp.path().join("muzjetter.exe.new");

        fs::write(&current_exe, b"MZ-old-binary").unwrap();
        fs::write(&staged_new, b"not-pe-header").unwrap();
        assert!(
            swap_executable_atomic(&current_exe, &staged_new).is_err(),
            "Should reject staged files without MZ PE header"
        );
        assert_eq!(fs::read(&current_exe).unwrap(), b"MZ-old-binary");

        fs::write(&staged_new, b"MZ-new-binary").unwrap();
        swap_executable_atomic(&current_exe, &staged_new).unwrap();
        assert_eq!(fs::read(&current_exe).unwrap(), b"MZ-new-binary");
        assert!(!staged_new.exists());
        assert_eq!(
            fs::read(tmp.path().join("muzjetter.exe.old")).unwrap(),
            b"MZ-old-binary"
        );
    }
}
