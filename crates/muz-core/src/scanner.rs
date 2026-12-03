use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use tracing::warn;
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::db::CatalogDb;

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
    },
    ZipArchive {
        path: PathBuf,
        size: u64,
        mtime_epoch: i64,
        audio_entries: Vec<ZipAudioEntry>,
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
    pub errors: Vec<String>,
}

/// Recursively scans `watch_dir` for `.mp3`, `.wav`, and `.zip` files containing audio.
/// Automatically skips `output_dir` (even if nested inside `watch_dir`) and `.muzjetter_tmp`.
pub fn scan_watch_directory(
    watch_dir: &Path,
    output_dir: Option<&Path>,
    db: Option<&CatalogDb>,
) -> ScanOutput {
    let mut result = ScanOutput::default();
    if !watch_dir.exists() {
        return result;
    }

    let norm_output = output_dir.map(normalize_cmp_path);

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
                if normalize_cmp_path(p) == *out {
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
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            result.items.push(DiscoveredItem::LooseAudio {
                path,
                format,
                size,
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

            if let Some(catalog) = db {
                if catalog
                    .is_zip_already_processed(&path, size, mtime_epoch)
                    .unwrap_or(false)
                {
                    result.skipped_already_processed_zips += 1;
                    continue;
                }
            }

            match inspect_zip_archive(&path, size, mtime_epoch) {
                Ok(Some(item)) => result.items.push(item),
                Ok(None) => {
                    // Non-music ZIP (0 audio files inside) — leave untouched.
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
    let mut non_audio_names = Vec::new();
    let mut total_uncompressed_bytes = 0u64;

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

        if let Some(format) = AudioFormat::from_path(&enclosed) {
            let uncompressed_size = entry.size();
            total_uncompressed_bytes = total_uncompressed_bytes.saturating_add(uncompressed_size);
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
                crc32: entry.crc32(),
            });
        } else {
            non_audio_names.push(enclosed.to_string_lossy().to_string());
        }
    }

    if audio_entries.is_empty() {
        return Ok(None);
    }

    Ok(Some(DiscoveredItem::ZipArchive {
        path: path.to_path_buf(),
        size,
        mtime_epoch,
        audio_entries,
        non_audio_names,
        total_uncompressed_bytes,
    }))
}

fn normalize_cmp_path(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}
