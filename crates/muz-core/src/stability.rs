use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Extensions used by browsers and download managers for incomplete files.
const PARTIAL_EXTENSIONS: &[&str] = &[
    "crdownload",
    "part",
    "tmp",
    "download",
    "!ut",
    "!qb",
    "aria2",
    "opdownload",
    "filepart",
    "muzpart",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStability {
    Ready,
    StillDownloading,
    NotFound,
}

#[derive(Debug, Clone)]
struct ObservedFile {
    size: u64,
    mtime: Option<SystemTime>,
    first_unchanged_at: Instant,
}

/// Ensures newly added files are completely downloaded and unlocked before processing.
#[derive(Debug, Default)]
pub struct StabilityTracker {
    observed: HashMap<PathBuf, ObservedFile>,
}

impl StabilityTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_partial_extension(path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let lower = ext.to_ascii_lowercase();
        PARTIAL_EXTENSIONS.iter().any(|p| *p == lower)
    }

    /// Evaluates whether `path` is complete, unlocked, and settled for at least `delay_secs`.
    pub fn check_path(&mut self, path: &Path, delay_secs: u64) -> FileStability {
        if Self::is_partial_extension(path) {
            return FileStability::StillDownloading;
        }

        let Ok(meta) = fs::metadata(path) else {
            self.observed.remove(path);
            return FileStability::NotFound;
        };

        if !meta.is_file() {
            return FileStability::NotFound;
        }

        let size = meta.len();
        if size == 0 {
            self.observed.insert(
                path.to_path_buf(),
                ObservedFile {
                    size: 0,
                    mtime: meta.modified().ok(),
                    first_unchanged_at: Instant::now(),
                },
            );
            return FileStability::StillDownloading;
        }

        if !can_acquire_exclusive_read(path) {
            // Reset stability timer because another process still holds an incompatible handle.
            self.observed.insert(
                path.to_path_buf(),
                ObservedFile {
                    size,
                    mtime: meta.modified().ok(),
                    first_unchanged_at: Instant::now(),
                },
            );
            return FileStability::StillDownloading;
        }

        let mtime = meta.modified().ok();
        let now = Instant::now();
        let delay = Duration::from_secs(delay_secs);

        let entry = self
            .observed
            .entry(path.to_path_buf())
            .or_insert_with(|| ObservedFile {
                size,
                mtime,
                first_unchanged_at: now,
            });

        if entry.size != size || entry.mtime != mtime {
            entry.size = size;
            entry.mtime = mtime;
            entry.first_unchanged_at = now;
            return FileStability::StillDownloading;
        }

        if now.duration_since(entry.first_unchanged_at) < delay {
            return FileStability::StillDownloading;
        }

        // Extra structural check for ZIP archives: ensure EOCD parses cleanly.
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            && !is_valid_zip_structure(path)
        {
            return FileStability::StillDownloading;
        }

        FileStability::Ready
    }

    pub fn forget(&mut self, path: &Path) {
        self.observed.remove(path);
    }

    pub fn prune_missing(&mut self) {
        self.observed.retain(|path, _| path.exists());
    }

    pub fn tracked_count(&self) -> usize {
        self.observed.len()
    }
}

/// Checks whether no other process holds an active write/exclusive lock on `path`.
/// Uses `.read(true).share_mode(0)` on Windows so read-only files pass while actively-written files fail.
fn can_acquire_exclusive_read(path: &Path) -> bool {
    let mut opts = OpenOptions::new();
    opts.read(true);

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }

    opts.open(path).is_ok()
}

fn is_valid_zip_structure(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    zip::ZipArchive::new(file).is_ok()
}
