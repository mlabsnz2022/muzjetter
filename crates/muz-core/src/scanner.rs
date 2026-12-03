use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use tracing::warn;
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::db::{normalize_db_path, CatalogDb};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioFormat {
    Mp3,
    Wav,
}

impl AudioFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("mp3") {
            Some(Self::Mp3)
        } else if ext.eq_ignore_ascii_case("wav") {
            Some(Self::Wav)
        } else {
            None
        }
    }

    pub fn ext_str(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZipKind {
    MusicTracks,
    SamplePack,
    AppPackage,
}

#[derive(Debug, Clone)]
pub struct ZipGenericEntry {
    pub index: usize,
    pub enclosed_path: PathBuf,
    pub uncompressed_size: u64,
    pub crc32: u32,
}

#[derive(Debug, Clone)]
pub struct ZipAudioEntry {
    pub index: usize,
    pub enclosed_path: PathBuf,
    pub file_name: String,
    pub parent_folder_name: Option<String>,
    pub format: AudioFormat,
    pub uncompressed_size: u64,
    pub crc32: u32,
}

#[derive(Debug, Clone)]
pub enum DiscoveredItem {
    LooseAudio {
        path: PathBuf,
        format: AudioFormat,
        size: u64,
        mtime_epoch: i64,
    },
    ZipArchive {
        path: PathBuf,
        size: u64,
        mtime_epoch: i64,
        kind: ZipKind,
        audio_entries: Vec<ZipAudioEntry>,
        all_entries: Vec<ZipGenericEntry>,
        non_audio_names: Vec<String>,
        total_uncompressed_bytes: u64,
    },
}

impl DiscoveredItem {
    pub fn path(&self) -> &Path {
        match self {
            Self::LooseAudio { path, .. } | Self::ZipArchive { path, .. } => path,
        }
    }
}

#[derive(Debug, Default)]
pub struct ScanOutput {
    pub items: Vec<DiscoveredItem>,
    pub skipped_already_processed_zips: usize,
    pub skipped_already_scanned: usize,
    pub errors: Vec<String>,
}

/// Recursively scans `watch_dir` for new or modified `.mp3`, `.wav`, and `.zip` files containing audio.
/// Skips files already recorded in `CatalogDb` for `watch_dir`, and skips `output_dir` / `.muzjetter_tmp`.
pub fn scan_watch_directory(
    watch_dir: &Path,
    output_dir: Option<&Path>,
    db: Option<&CatalogDb>,
    record_empty_zips: bool,
) -> ScanOutput {
    let mut result = ScanOutput::default();
    if !watch_dir.exists() {
        return result;
    }

    let norm_output = output_dir.map(normalize_db_path);
    let scanned_map = db
        .and_then(|d| d.load_scanned_map_for_root(watch_dir).ok())
        .unwrap_or_default();

    let walker = WalkDir::new(watch_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            let p = entry.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == ".muzjetter_tmp")
            {
                return false;
            }
            if let Some(ref out) = norm_output {
                if normalize_db_path(p) == *out {
                    return false;
                }
            }
            true
        });

    for entry_res in walker {
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                result.errors.push(format!("Walk error: {err}"));
                continue;
            }
        };

        if !entry.file_type().is_file() {
            continue;
        }

        let path = entry.path().to_path_buf();

        if let Some(format) = AudioFormat::from_path(&path) {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size = meta.len();
            let mtime_epoch = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let norm_file = normalize_db_path(&path);
            if let Some(&(prev_size, prev_mtime)) = scanned_map.get(&norm_file) {
                if prev_size == size && (prev_mtime - mtime_epoch).abs() <= 2 {
                    result.skipped_already_scanned += 1;
                    continue;
                }
            }

            result.items.push(DiscoveredItem::LooseAudio {
                path,
                format,
                size,
                mtime_epoch,
            });
            continue;
        }

        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let size = meta.len();
            let mtime_epoch = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let norm_file = normalize_db_path(&path);
            if let Some(&(prev_size, prev_mtime)) = scanned_map.get(&norm_file) {
                if prev_size == size && (prev_mtime - mtime_epoch).abs() <= 2 {
                    result.skipped_already_scanned += 1;
                    result.skipped_already_processed_zips += 1;
                    continue;
                }
            }

            if let Some(catalog) = db {
                if catalog
                    .is_zip_already_processed(&path, size, mtime_epoch)
                    .unwrap_or(false)
                {
                    result.skipped_already_scanned += 1;
                    result.skipped_already_processed_zips += 1;
                    continue;
                }
            }

            match inspect_zip_archive(&path, size, mtime_epoch) {
                Ok(Some(item)) => result.items.push(item),
                Ok(None) => {
                    // Non-music ZIP (0 audio files inside) — leave untouched and remember it.
                    if record_empty_zips {
                        if let Some(catalog) = db {
                            let _ = catalog.record_scanned_source_file(
                                watch_dir,
                                &path,
                                "non_audio_zip",
                                size,
                                mtime_epoch,
                                "skipped_empty",
                                Some("No audio files inside archive"),
                            );
                        }
                    }
                }
                Err(err) => {
                    warn!("Skipping unreadable ZIP {}: {err}", path.display());
                    result
                        .errors
                        .push(format!("Could not inspect ZIP {}: {err}", path.display()));
                }
            }
        }
    }

    // Deterministic order: shallowest / alphabetical path first
    result.items.sort_by(|a, b| {
        let da = a.path().components().count();
        let db = b.path().components().count();
        da.cmp(&db).then_with(|| a.path().cmp(b.path()))
    });

    result
}

pub fn inspect_zip_archive(
    path: &Path,
    size: u64,
    mtime_epoch: i64,
) -> anyhow::Result<Option<DiscoveredItem>> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut audio_entries = Vec::new();
    let mut all_entries = Vec::new();
    let mut non_audio_names = Vec::new();
    let mut audio_uncompressed_bytes = 0u64;
    let mut all_uncompressed_bytes = 0u64;

    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }

        // Zip-Slip guard: skip any entry with unsafe traversal components.
        let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };

        let Some(file_name) = enclosed
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string)
        else {
            continue;
        };

        // Skip macOS resource fork junk files like `._Track.mp3` inside `__MACOSX`
        if file_name.starts_with("._")
            || enclosed
                .components()
                .any(|c| c.as_os_str() == "__MACOSX")
        {
            continue;
        }

        let uncompressed_size = entry.size();
        let crc32 = entry.crc32();
        all_uncompressed_bytes = all_uncompressed_bytes.saturating_add(uncompressed_size);
        all_entries.push(ZipGenericEntry {
            index: i,
            enclosed_path: enclosed.clone(),
            uncompressed_size,
            crc32,
        });

        if let Some(format) = AudioFormat::from_path(&enclosed) {
            audio_uncompressed_bytes = audio_uncompressed_bytes.saturating_add(uncompressed_size);
            let parent_folder_name = enclosed
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);

            audio_entries.push(ZipAudioEntry {
                index: i,
                enclosed_path: enclosed,
                file_name,
                parent_folder_name,
                format,
                uncompressed_size,
                crc32,
            });
        } else {
            non_audio_names.push(enclosed.to_string_lossy().to_string());
        }
    }

    let Some(kind) = classify_zip(path, &audio_entries, &all_entries) else {
        return Ok(None);
    };

    let total_uncompressed_bytes = match kind {
        ZipKind::MusicTracks => audio_uncompressed_bytes,
        ZipKind::SamplePack | ZipKind::AppPackage => all_uncompressed_bytes,
    };

    Ok(Some(DiscoveredItem::ZipArchive {
        path: path.to_path_buf(),
        size,
        mtime_epoch,
        kind,
        audio_entries,
        all_entries,
        non_audio_names,
        total_uncompressed_bytes,
    }))
}

const APP_EXTENSIONS: &[&str] = &[
    "exe", "msi", "msp", "msu", "bat", "cmd", "ps1", "vbs", "dll", "vst", "vst3", "clap",
    "aaxplugin", "component", "pkg", "dmg", "appimage", "deb", "rpm", "so", "dylib", "appx",
    "msix",
];

const APP_BUNDLE_SUFFIXES: &[&str] = &[".vst3", ".app", ".component", ".aaxplugin"];

const PRODUCTION_EXTRA_EXTENSIONS: &[&str] = &[
    "mid", "midi", "fxp", "fxb", "nmsv", "adg", "alc", "als", "flp", "rx2", "rex", "sf2", "nki",
    "vital",
];

const SAMPLE_PACK_KEYWORDS: &[&str] = &[
    "sample pack",
    "samplepack",
    "sample market",
    "one-shots",
    "oneshots",
    "one shots",
    "drum kit",
    "drumkit",
    "construction kit",
];

pub fn classify_zip(
    zip_path: &Path,
    audio_entries: &[ZipAudioEntry],
    all_entries: &[ZipGenericEntry],
) -> Option<ZipKind> {
    if all_entries.iter().any(has_app_indicator) {
        return Some(ZipKind::AppPackage);
    }

    if audio_entries.is_empty() {
        return None;
    }

    if is_sample_pack(zip_path, audio_entries, all_entries) {
        return Some(ZipKind::SamplePack);
    }

    Some(ZipKind::MusicTracks)
}

fn has_app_indicator(entry: &ZipGenericEntry) -> bool {
    if let Some(ext) = entry.enclosed_path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if APP_EXTENSIONS.iter().any(|e| *e == lower) {
            return true;
        }
    }

    for comp in entry.enclosed_path.components() {
        let part = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if APP_BUNDLE_SUFFIXES.iter().any(|suf| part.ends_with(suf)) {
            return true;
        }
    }

    false
}

fn is_sample_pack(
    zip_path: &Path,
    audio_entries: &[ZipAudioEntry],
    all_entries: &[ZipGenericEntry],
) -> bool {
    let total = audio_entries.len();
    if total < 4 {
        return false;
    }

    let short_count = audio_entries
        .iter()
        .filter(|e| is_short_sample_size(e.format, e.uncompressed_size))
        .count();
    let short_ratio = short_count as f64 / total as f64;
    if short_ratio < 0.60 {
        return false;
    }

    let sequential_count = count_sequential_audio_files(audio_entries);
    let sequential_ratio = sequential_count as f64 / total as f64;

    if sequential_count >= 4 || (sequential_count >= 3 && sequential_ratio >= 0.40) {
        return true;
    }

    if total >= 15 && short_ratio >= 0.80 {
        return true;
    }

    let has_production_extras = all_entries.iter().any(|e| {
        e.enclosed_path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| {
                let lower = x.to_ascii_lowercase();
                PRODUCTION_EXTRA_EXTENSIONS.iter().any(|p| *p == lower)
            })
    });

    let zip_lower = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let has_sample_pack_name = SAMPLE_PACK_KEYWORDS
        .iter()
        .any(|kw| zip_lower.contains(kw))
        || all_entries.iter().any(|e| {
            let p = e.enclosed_path.to_string_lossy().to_ascii_lowercase();
            SAMPLE_PACK_KEYWORDS.iter().any(|kw| p.contains(kw))
        });

    short_ratio >= 0.75 && (has_production_extras || has_sample_pack_name)
}

fn is_short_sample_size(format: AudioFormat, uncompressed_size: u64) -> bool {
    match format {
        // ~47s of 16-bit 44.1kHz stereo PCM WAV is ~8 MB
        AudioFormat::Wav => uncompressed_size < 8_000_000,
        // ~60s of 128 kbps MP3 is ~960 KB
        AudioFormat::Mp3 => uncompressed_size < 960_000,
    }
}

fn count_sequential_audio_files(audio_entries: &[ZipAudioEntry]) -> usize {
    // Group by (parent_folder, normalized_prefix) -> (distinct_numbers, entry_count)
    let mut groups: HashMap<(String, String), (HashSet<u32>, usize)> = HashMap::new();

    for entry in audio_entries {
        let stem = Path::new(&entry.file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if let Some((prefix, num)) = split_trailing_sequence_stem(stem) {
            let folder = entry
                .enclosed_path
                .parent()
                .map(|p| p.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let grp = groups.entry((folder, prefix)).or_default();
            grp.0.insert(num);
            grp.1 += 1;
        }
    }

    groups
        .into_values()
        .filter(|(nums, _)| nums.len() >= 2)
        .map(|(_, count)| count)
        .sum()
}

fn split_trailing_sequence_stem(stem: &str) -> Option<(String, u32)> {
    let trimmed = stem.trim();
    if trimmed.is_empty() {
        return None;
    }
    let split_idx = trimmed
        .rfind(|c: char| !c.is_ascii_digit())
        .map(|i| i + trimmed[i..].chars().next().map_or(0, char::len_utf8))
        .unwrap_or(0);
    let digits = &trimmed[split_idx..];
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    let prefix = trimmed[..split_idx]
        .trim_end_matches(['_', '-', ' ', '.'])
        .trim();
    let alpha_count = prefix.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if alpha_count < 2 {
        return None;
    }
    let num = digits.parse::<u32>().ok()?;
    Some((prefix.to_ascii_lowercase(), num))
}
