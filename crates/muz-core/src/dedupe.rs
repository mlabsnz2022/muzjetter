use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::Result;
use walkdir::WalkDir;

use crate::config::DedupeMode;
use crate::db::{CatalogDb, NewTrack, TrackStatus};
use crate::genre::{sanitize_windows_folder_name, GenreEngine, MUSIC_ROOT_FOLDER};
use crate::metadata::{extract_metadata, MetadataHints};
use crate::scanner::AudioFormat;

#[derive(Debug, Clone)]
pub enum DuplicateCheckResult {
    Unique { blake3_hash: Option<String> },
    Duplicate {
        matched_path: String,
        blake3_hash: Option<String>,
    },
}

/// In-memory index of files added during the current batch (essential for Dry-Run mode as well).
#[derive(Debug, Default)]
pub struct BatchIndex {
    /// size -> list of (path_string, optional_blake3_hash)
    by_size: HashMap<u64, Vec<(String, Option<String>)>>,
}

impl BatchIndex {
    pub fn record(&mut self, size: u64, path: String, hash: Option<String>) {
        self.by_size.entry(size).or_default().push((path, hash));
    }

    pub fn candidates(&self, size: u64) -> Option<&[(String, Option<String>)]> {
        self.by_size.get(&size).map(Vec::as_slice)
    }
}

/// Computes BLAKE3 hex digest using a 64 KB streaming buffer.
pub fn compute_blake3(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Checks whether a candidate file duplicates an already-sorted file in SQLite or in the current batch.
pub fn check_duplicate(
    candidate_path: &Path,
    file_size: u64,
    precomputed_hash: Option<String>,
    mode: DedupeMode,
    db: &CatalogDb,
    batch_index: &BatchIndex,
) -> Result<DuplicateCheckResult> {
    let db_matches = db.find_tracks_by_size(file_size)?;
    let batch_matches = batch_index.candidates(file_size);

    let has_any_size_match =
        !db_matches.is_empty() || batch_matches.is_some_and(|v| !v.is_empty());

    if !has_any_size_match {
        return Ok(DuplicateCheckResult::Unique {
            blake3_hash: precomputed_hash,
        });
    }

    if mode == DedupeMode::StrictSizeOnly {
        let matched_path = db_matches
            .first()
            .map(|t| t.file_path.clone())
            .or_else(|| {
                batch_matches
                    .and_then(|v| v.first())
                    .map(|(p, _)| p.clone())
            })
            .unwrap_or_default();
        return Ok(DuplicateCheckResult::Duplicate {
            matched_path,
            blake3_hash: precomputed_hash,
        });
    }

    // SizeAndBlake3 mode: compute candidate hash once, then compare against matching-size records.
    let cand_hash = match precomputed_hash {
        Some(h) => h,
        None => compute_blake3(candidate_path)?,
    };

    for existing in db_matches {
        // Only match against existing files that still exist on disk
        if !Path::new(&existing.file_path).exists() {
            continue;
        }
        let existing_hash = match existing.blake3_hash {
            Some(h) => h,
            None => {
                if let Ok(h) = compute_blake3(Path::new(&existing.file_path)) {
                    let _ = db.update_track_hash(existing.id, &h);
                    h
                } else {
                    continue;
                }
            }
        };
        if existing_hash == cand_hash {
            return Ok(DuplicateCheckResult::Duplicate {
                matched_path: existing.file_path,
                blake3_hash: Some(cand_hash),
            });
        }
    }

    if let Some(batch_items) = batch_matches {
        for (existing_path, existing_hash_opt) in batch_items {
            let existing_hash = match existing_hash_opt {
                Some(h) => h.clone(),
                None => {
                    let p = Path::new(existing_path);
                    if p.exists() {
                        match compute_blake3(p) {
                            Ok(h) => h,
                            Err(_) => continue,
                        }
                    } else {
                        continue;
                    }
                }
            };
            if existing_hash == cand_hash {
                return Ok(DuplicateCheckResult::Duplicate {
                    matched_path: existing_path.clone(),
                    blake3_hash: Some(cand_hash),
                });
            }
        }
    }

    Ok(DuplicateCheckResult::Unique {
        blake3_hash: Some(cand_hash),
    })
}

/// Scans `output_dir` for any pre-existing `.mp3`/`.wav` files not yet in SQLite so
/// duplicate detection and genre counts reflect existing files in the destination folder.
pub fn sync_existing_output_library(
    output_dir: &Path,
    genre_engine: &GenreEngine,
    db: &CatalogDb,
) -> Result<usize> {
    if !output_dir.exists() {
        return Ok(0);
    }

    let _ = db.remove_missing_tracks_under(output_dir);

    let mut added = 0usize;
    let walker = WalkDir::new(output_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if name == ".muzjetter_tmp" {
                return false;
            }
            // Skip top-level SAMPLEPACKS, APPS, SETS, and ERRORED buckets so sample loops / app demos / exported sets / quarantined archives aren't re-indexed as music tracks
            if e.depth() == 1
                && (name.eq_ignore_ascii_case("SAMPLEPACKS")
                    || name.eq_ignore_ascii_case("APPS")
                    || name.eq_ignore_ascii_case("SETS")
                    || name.eq_ignore_ascii_case("ERRORED"))
            {
                return false;
            }
            true
        });

    for entry_res in walker {
        let Ok(entry) = entry_res else {
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(fmt) = AudioFormat::from_path(path) else {
            continue;
        };
        if db.track_exists_by_path(path).unwrap_or(false) {
            continue;
        }

        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let rel = path.strip_prefix(output_dir).unwrap_or(path);
        let mut comps = rel.components();
        let top_folder = comps
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .unwrap_or("UNKNOWN");
        let second_folder = comps.next().and_then(|c| c.as_os_str().to_str());

        let (status, genre_name) = if top_folder.eq_ignore_ascii_case(MUSIC_ROOT_FOLDER) {
            match second_folder {
                Some(sub) => (TrackStatus::Sorted, sanitize_windows_folder_name(sub)),
                None => (TrackStatus::Unknown, "UNKNOWN".to_string()),
            }
        } else if top_folder.eq_ignore_ascii_case("DUPES") {
            (TrackStatus::Dupe, "DUPES".to_string())
        } else if top_folder.eq_ignore_ascii_case("UNKNOWN") {
            (TrackStatus::Unknown, "UNKNOWN".to_string())
        } else if top_folder.eq_ignore_ascii_case("LOOPS") {
            (TrackStatus::Sorted, "LOOPS".to_string())
        } else if top_folder.eq_ignore_ascii_case("AI_GENERATED") {
            (TrackStatus::Sorted, "AI_GENERATED".to_string())
        } else {
            (TrackStatus::Sorted, sanitize_windows_folder_name(top_folder))
        };

        let meta = extract_metadata(path, genre_engine, MetadataHints::default());
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();

        let new_track = NewTrack {
            file_path: path.to_string_lossy().to_string(),
            original_path: path.to_string_lossy().to_string(),
            source_zip: None,
            file_name,
            extension: fmt.ext_str().to_string(),
            file_size: size,
            blake3_hash: None, // Computed lazily only if a size collision occurs
            genre: genre_name,
            genre_source: meta
                .genre_source
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| "Folder".to_string()),
            raw_tag_genre: meta.raw_genre,
            artist: meta.artist,
            title: meta.title,
            album: meta.album,
            bpm: meta.bpm,
            duration_secs: meta.duration_secs,
            status,
            duplicate_of_path: None,
            batch_id: "existing_sync".to_string(),
        };

        db.insert_track(&new_track)?;
        added += 1;
    }

    Ok(added)
}

/// Computes a collision-free destination path inside `target_dir`.
pub fn unique_destination_path(target_dir: &Path, desired_filename: &str, is_dupe: bool) -> PathBuf {
    let candidate = target_dir.join(desired_filename);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(desired_filename);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("track");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");

    let mut counter = 2usize;
    loop {
        let name = if is_dupe {
            if ext.is_empty() {
                format!("{stem} (dupe {counter})")
            } else {
                format!("{stem} (dupe {counter}).{ext}")
            }
        } else if ext.is_empty() {
            format!("{stem} ({counter})")
        } else {
            format!("{stem} ({counter}).{ext}")
        };
        let next = target_dir.join(name);
        if !next.exists() {
            return next;
        }
        counter += 1;
    }
}
