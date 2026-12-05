use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Once;

use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

pub const CURRENT_DISCLAIMER_VERSION: u32 = 1;

/// Duplicate detection strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DedupeMode {
    /// Match exact byte size first, then verify identical content with BLAKE3.
    #[default]
    SizeAndBlake3,
    /// Route any file with an identical byte size to DUPES.
    StrictSizeOnly,
}

impl DedupeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::SizeAndBlake3 => "Size + BLAKE3 Verified",
            Self::StrictSizeOnly => "Strict Size-Only",
        }
    }
}

/// Persistent user configuration stored in `%APPDATA%\MuzJetter\config\config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub watch_dir: Option<PathBuf>,
    pub output_dir: Option<PathBuf>,
    pub auto_scan_enabled: bool,
    pub scan_interval_secs: u64,
    pub instant_watch_enabled: bool,
    pub stability_delay_secs: u64,
    pub dry_run: bool,
    pub dedupe_mode: DedupeMode,
    pub delete_to_recycle_bin: bool,
    pub hide_loops_in_library: bool,
    pub copy_instead_of_move: bool,
    pub disclaimer_accepted_version: u32,
    pub acknowledged_watch_dirs: Vec<String>,
    pub low_disk_warn_gb: f64,
    pub low_disk_critical_gb: f64,
    pub audio_output_device: Option<String>,
    pub audio_volume: f32,
    pub genre_aliases: BTreeMap<String, String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            watch_dir: None,
            output_dir: None,
            auto_scan_enabled: false,
            scan_interval_secs: 300,
            instant_watch_enabled: false,
            stability_delay_secs: 5,
            dry_run: false,
            dedupe_mode: DedupeMode::SizeAndBlake3,
            delete_to_recycle_bin: true,
            hide_loops_in_library: false,
            copy_instead_of_move: false,
            disclaimer_accepted_version: 0,
            acknowledged_watch_dirs: Vec::new(),
            low_disk_warn_gb: 10.0,
            low_disk_critical_gb: 2.0,
            audio_output_device: None,
            audio_volume: 0.85,
            genre_aliases: default_genre_aliases(),
        }
    }
}

/// Default genre alias map (lowercase key -> canonical folder name).
pub fn default_genre_aliases() -> BTreeMap<String, String> {
    let pairs = [
        ("dnb", "Drum & Bass"),
        ("d&b", "Drum & Bass"),
        ("drum and bass", "Drum & Bass"),
        ("drum n bass", "Drum & Bass"),
        ("drum'n'bass", "Drum & Bass"),
        ("drumnbass", "Drum & Bass"),
        ("drum & bass", "Drum & Bass"),
        ("jungle / drum & bass", "Drum & Bass"),
        ("hip hop", "Hip-Hop"),
        ("hiphop", "Hip-Hop"),
        ("hip-hop", "Hip-Hop"),
        ("hip hop / rap", "Hip-Hop"),
        ("rap", "Hip-Hop"),
        ("rnb", "R&B"),
        ("r&b", "R&B"),
        ("rhythm and blues", "R&B"),
        ("ukg", "UK Garage"),
        ("uk garage", "UK Garage"),
        ("2-step", "UK Garage"),
        ("lofi", "Lo-Fi"),
        ("lo-fi", "Lo-Fi"),
        ("lo fi", "Lo-Fi"),
        ("psy", "Psytrance"),
        ("psy-trance", "Psytrance"),
        ("psytrance", "Psytrance"),
        ("techhouse", "Tech House"),
        ("tech-house", "Tech House"),
        ("deephouse", "Deep House"),
        ("deep-house", "Deep House"),
        ("basshouse", "Bass House"),
        ("afrohouse", "Afro House"),
        ("edm", "EDM"),
        ("synth-pop", "Synthpop"),
        ("synthwave", "Synthwave"),
        ("idm", "IDM"),
        ("ebm", "EBM"),
        ("hardstyle", "Hardstyle"),
        ("dubstep", "Dubstep"),
        ("trap", "Trap"),
    ];

    pairs
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

impl AppConfig {
    /// Returns the base data directory for MuzJetter (`%APPDATA%\MuzJetter\config` on Windows),
    /// migrating existing state from legacy `MuzJetter2` once if the new directory is empty.
    pub fn data_dir() -> PathBuf {
        static MIGRATE_ONCE: Once = Once::new();
        if let Some(proj) = ProjectDirs::from("", "", "MuzJetter") {
            let new_dir = proj.config_dir().to_path_buf();
            MIGRATE_ONCE.call_once(|| {
                if let Some(legacy_proj) = ProjectDirs::from("", "", "MuzJetter2") {
                    let _ = migrate_dir_if_empty(legacy_proj.config_dir(), &new_dir);
                }
            });
            new_dir
        } else {
            PathBuf::from(".")
        }
    }

    pub fn config_path() -> PathBuf {
        Self::data_dir().join("config.toml")
    }

    pub fn db_path() -> PathBuf {
        Self::data_dir().join("catalog.db")
    }

    /// Loads config from disk or writes and returns defaults if missing.
    pub fn load() -> Result<Self> {
        let path = Self::config_path();
        if !path.exists() {
            let cfg = Self::default();
            let _ = cfg.save();
            return Ok(cfg);
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("Failed to read config from {}", path.display()))?;
        let mut cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("Failed to parse config at {}", path.display()))?;
        if cfg.genre_aliases.is_empty() {
            cfg.genre_aliases = default_genre_aliases();
        }
        if cfg.scan_interval_secs < 10 {
            cfg.scan_interval_secs = 10;
        }
        if cfg.low_disk_critical_gb < 0.2 {
            cfg.low_disk_critical_gb = 0.2;
        }
        if cfg.low_disk_warn_gb < cfg.low_disk_critical_gb {
            cfg.low_disk_warn_gb = cfg.low_disk_critical_gb + 1.0;
        }
        Ok(cfg)
    }

    /// Saves config to `%APPDATA%\MuzJetter\config\config.toml`.
    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create config dir {}", parent.display()))?;
        }
        let serialized = toml::to_string_pretty(self).context("Failed to serialize config")?;
        fs::write(&path, serialized)
            .with_context(|| format!("Failed to write config to {}", path.display()))?;
        Ok(())
    }
}

/// Copies files and subdirectories from `legacy_dir` into `new_dir` once if `legacy_dir` exists
/// and `new_dir` does not already contain `config.toml` or `catalog.db`.
/// Never overwrites existing files in `new_dir` and never deletes `legacy_dir`.
fn migrate_dir_if_empty(legacy_dir: &Path, new_dir: &Path) -> Result<bool> {
    if !legacy_dir.is_dir() || legacy_dir == new_dir {
        return Ok(false);
    }
    if new_dir.join("config.toml").exists() || new_dir.join("catalog.db").exists() {
        return Ok(false);
    }
    copy_dir_non_destructive(legacy_dir, new_dir)?;
    Ok(true)
}

fn copy_dir_non_destructive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_non_destructive(&src_path, &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_dir_copies_legacy_files_and_models_when_dest_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("MuzJetter2").join("config");
        let new_dir = tmp.path().join("MuzJetter").join("config");

        fs::create_dir_all(legacy.join("models")).unwrap();
        fs::write(legacy.join("config.toml"), "dry_run = true\n").unwrap();
        fs::write(legacy.join("catalog.db"), b"sqlite-bytes").unwrap();
        fs::write(legacy.join("models").join("model.onnx"), b"onnx-bytes").unwrap();

        let migrated = migrate_dir_if_empty(&legacy, &new_dir).unwrap();
        assert!(migrated);
        assert_eq!(
            fs::read_to_string(new_dir.join("config.toml")).unwrap(),
            "dry_run = true\n"
        );
        assert_eq!(
            fs::read(new_dir.join("catalog.db")).unwrap(),
            b"sqlite-bytes"
        );
        assert_eq!(
            fs::read(new_dir.join("models").join("model.onnx")).unwrap(),
            b"onnx-bytes"
        );
        // Legacy files stay intact
        assert!(legacy.join("config.toml").exists());
    }

    #[test]
    fn migrate_dir_skips_when_dest_already_initialized() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("MuzJetter2").join("config");
        let new_dir = tmp.path().join("MuzJetter").join("config");

        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&new_dir).unwrap();
        fs::write(legacy.join("config.toml"), "dry_run = true\n").unwrap();
        fs::write(legacy.join("catalog.db"), b"legacy-db").unwrap();
        fs::write(new_dir.join("config.toml"), "dry_run = false\n").unwrap();

        let migrated = migrate_dir_if_empty(&legacy, &new_dir).unwrap();
        assert!(!migrated);
        assert_eq!(
            fs::read_to_string(new_dir.join("config.toml")).unwrap(),
            "dry_run = false\n"
        );
        assert!(!new_dir.join("catalog.db").exists());
    }
}
