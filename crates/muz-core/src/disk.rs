use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sysinfo::Disks;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiskHealth {
    Ok,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskStatus {
    pub path: PathBuf,
    pub mount_point: String,
    pub available_bytes: u64,
    pub total_bytes: u64,
    pub available_gb: f64,
    pub total_gb: f64,
    pub health: DiskHealth,
}

const BYTES_PER_GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Inspects free/total space on the drive containing `path`.
pub fn check_disk_status(path: &Path, warn_gb: f64, critical_gb: f64) -> Option<DiskStatus> {
    let disks = Disks::new_with_refreshed_list();
    let normalized_target = normalize_for_mount_match(path);

    let mut best_match: Option<(&sysinfo::Disk, usize)> = None;
    for disk in disks.list() {
        let mount = disk.mount_point().to_string_lossy().to_string();
        let mount_norm = mount.to_ascii_uppercase();
        if normalized_target.starts_with(&mount_norm) {
            let len = mount_norm.len();
            if best_match.as_ref().is_none_or(|(_, best_len)| len > *best_len) {
                best_match = Some((disk, len));
            }
        }
    }

    // Fallback to drive letter match on Windows (e.g., "C:\") if path wasn't canonicalized
    if best_match.is_none() {
        if let Some(drive_prefix) = extract_windows_drive_prefix(&normalized_target) {
            for disk in disks.list() {
                let mount = disk.mount_point().to_string_lossy().to_ascii_uppercase();
                if mount.starts_with(&drive_prefix) {
                    best_match = Some((disk, mount.len()));
                    break;
                }
            }
        }
    }

    let (disk, _) = best_match?;
    let available_bytes = disk.available_space();
    let total_bytes = disk.total_space();
    let available_gb = available_bytes as f64 / BYTES_PER_GB;
    let total_gb = total_bytes as f64 / BYTES_PER_GB;

    let health = if available_gb <= critical_gb {
        DiskHealth::Critical
    } else if available_gb <= warn_gb {
        DiskHealth::Warning
    } else {
        DiskHealth::Ok
    };

    Some(DiskStatus {
        path: path.to_path_buf(),
        mount_point: disk.mount_point().to_string_lossy().to_string(),
        available_bytes,
        total_bytes,
        available_gb,
        total_gb,
        health,
    })
}

/// Checks if `path`'s drive has at least `required_bytes` plus the critical reserve.
pub fn has_enough_space(path: &Path, required_bytes: u64, critical_gb: f64) -> bool {
    let Some(status) = check_disk_status(path, critical_gb, critical_gb) else {
        // If drive cannot be queried (e.g., UNC path), don't block processing.
        return true;
    };
    let reserve_bytes = (critical_gb * BYTES_PER_GB) as u64;
    status.available_bytes >= required_bytes.saturating_add(reserve_bytes)
}

fn normalize_for_mount_match(path: &Path) -> String {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let s = abs.to_string_lossy().to_string();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    stripped.to_ascii_uppercase()
}

fn extract_windows_drive_prefix(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:\\", bytes[0] as char))
    } else {
        None
    }
}
