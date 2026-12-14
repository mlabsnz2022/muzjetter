use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

use crate::db::{CatalogDb, TrackRecord};
use crate::disk::has_enough_space;
use crate::genre::sanitize_windows_folder_name;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaylistExportMode {
    Copy,
    Move,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistExportOptions {
    pub playlist_name: String,
    pub track_ids: Vec<i64>,
    pub dest_parent_dir: PathBuf,
    pub mode: PlaylistExportMode,
    pub prefix_track_numbers: bool,
    pub write_m3u8: bool,
    pub overwrite_existing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchPlaylistExportItem {
    pub playlist_name: String,
    pub track_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchPlaylistExportOptions {
    pub playlists: Vec<BatchPlaylistExportItem>,
    pub dest_parent_dir: PathBuf,
    pub mode: PlaylistExportMode,
    pub prefix_track_numbers: bool,
    pub write_m3u8: bool,
    pub overwrite_existing: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaylistExportSummary {
    pub playlist_name: String,
    pub export_dir: PathBuf,
    pub mode: Option<PlaylistExportMode>,
    pub exported_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub total_bytes: u64,
    pub m3u8_path: Option<PathBuf>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatchPlaylistExportSummary {
    pub dest_parent_dir: PathBuf,
    pub mode: Option<PlaylistExportMode>,
    pub playlists_exported: usize,
    pub playlists_skipped_empty: usize,
    pub exported_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub total_bytes: u64,
    pub errors: Vec<String>,
}

/// Formats an exported filename with a zero-padded 1-based playlist position prefix
/// (`01 - Track.mp3` for sets under 100 tracks, `001 - Track.mp3` for 100+ tracks).
pub fn format_numbered_export_filename(
    position_1based: usize,
    total_tracks: usize,
    original_file_name: &str,
) -> String {
    let width = if total_tracks >= 100 { 3 } else { 2 };
    format!("{position_1based:0width$} - {original_file_name}")
}

fn resolve_unique_folder_name(raw_name: &str, used_lower: &mut HashSet<String>) -> String {
    let base = sanitize_windows_folder_name(raw_name.trim());
    let base = if base.trim().is_empty() {
        "Playlist".to_string()
    } else {
        base
    };
    if used_lower.insert(base.to_ascii_lowercase()) {
        return base;
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base} ({suffix})");
        if used_lower.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
        suffix += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn export_single_playlist_tracks<F>(
    tracks: &[TrackRecord],
    folder_name: &str,
    dest_parent_dir: &Path,
    mode: PlaylistExportMode,
    prefix_track_numbers: bool,
    write_m3u8: bool,
    overwrite_existing: bool,
    moved_paths: &mut HashMap<i64, PathBuf>,
    moved_track_ids: &mut Vec<i64>,
    mut on_track: F,
) -> Result<PlaylistExportSummary>
where
    F: FnMut(usize, &str),
{
    let export_dir = dest_parent_dir.join(folder_name);
    fs::create_dir_all(&export_dir).with_context(|| {
        format!(
            "Failed to create set export directory {}",
            export_dir.display()
        )
    })?;

    let mut summary = PlaylistExportSummary {
        playlist_name: folder_name.to_string(),
        export_dir: export_dir.clone(),
        mode: Some(mode),
        ..Default::default()
    };

    let mut m3u_entries: Vec<(i64, String, String)> = Vec::with_capacity(tracks.len());

    for (idx, track) in tracks.iter().enumerate() {
        let pos = idx + 1;
        on_track(idx, &track.file_name);

        let moved_prev_path = moved_paths.get(&track.id).cloned();
        let src_path_buf = moved_prev_path
            .as_deref()
            .unwrap_or_else(|| Path::new(&track.file_path));
        if !src_path_buf.is_file() {
            summary.failed_count += 1;
            summary
                .errors
                .push(format!("Missing source file: {}", track.file_path));
            continue;
        }

        let dest_file_name = if prefix_track_numbers {
            format_numbered_export_filename(pos, tracks.len(), &track.file_name)
        } else {
            track.file_name.clone()
        };
        let dest_path = export_dir.join(&dest_file_name);

        let display_title = match (&track.artist, &track.title) {
            (Some(a), Some(t)) => format!("{a} - {t}"),
            _ => track.file_name.clone(),
        };
        let extinf_secs = track
            .duration_secs
            .map(|d| d.max(0.0).round() as i64)
            .unwrap_or(-1);

        if dest_path.exists() && !overwrite_existing {
            summary.skipped_count += 1;
            m3u_entries.push((extinf_secs, display_title, dest_file_name));
            continue;
        }

        if dest_path.exists() && overwrite_existing {
            if let Err(err) = fs::remove_file(&dest_path) {
                summary.failed_count += 1;
                summary.errors.push(format!(
                    "Failed to overwrite {}: {err}",
                    dest_path.display()
                ));
                continue;
            }
        }

        let src_len = fs::metadata(src_path_buf)
            .map(|m| m.len())
            .unwrap_or(track.file_size);
        let op_res = if mode == PlaylistExportMode::Copy || moved_prev_path.is_some() {
            fs::copy(src_path_buf, &dest_path).map(|_| ())
        } else {
            move_file_with_fallback(src_path_buf, &dest_path)
        };

        match op_res {
            Ok(()) => {
                summary.exported_count += 1;
                summary.total_bytes = summary.total_bytes.saturating_add(src_len);
                m3u_entries.push((extinf_secs, display_title, dest_file_name));
                if mode == PlaylistExportMode::Move && moved_prev_path.is_none() {
                    moved_paths.insert(track.id, dest_path.clone());
                    moved_track_ids.push(track.id);
                }
            }
            Err(err) => {
                summary.failed_count += 1;
                summary
                    .errors
                    .push(format!("Failed exporting {}: {err}", track.file_name));
            }
        }
    }

    if write_m3u8 && !m3u_entries.is_empty() {
        let m3u8_path = export_dir.join(format!("{folder_name}.m3u8"));
        let mut content = String::from("#EXTM3U\n");
        for (secs, title, file_name) in &m3u_entries {
            content.push_str(&format!("#EXTINF:{secs},{title}\n{file_name}\n"));
        }
        fs::write(&m3u8_path, content.as_bytes()).with_context(|| {
            format!("Failed to write playlist file {}", m3u8_path.display())
        })?;
        summary.m3u8_path = Some(m3u8_path);
    }

    Ok(summary)
}

/// Exports ordered playlist tracks into `<dest_parent_dir>/<sanitized playlist_name>/`.
///
/// Optionally prefixes filenames by playlist order (`01 - ...`), writes a relative `.m3u8`
/// playlist file, and in `Move` mode removes moved track rows from the genre library catalog.
pub fn export_playlist<F>(
    db: &CatalogDb,
    options: &PlaylistExportOptions,
    mut on_progress: F,
) -> Result<PlaylistExportSummary>
where
    F: FnMut(u64, u64, &str),
{
    let tracks = db.get_tracks_by_ids(&options.track_ids)?;
    if tracks.is_empty() {
        return Err(anyhow!("Playlist has no tracks to export"));
    }

    let safe_name = sanitize_windows_folder_name(options.playlist_name.trim());
    if safe_name.trim().is_empty() {
        return Err(anyhow!("Playlist name cannot be empty"));
    }

    let mut needed_bytes: u64 = 0;
    let mut largest_bytes: u64 = 0;
    for t in &tracks {
        let p = Path::new(&t.file_path);
        if let Ok(meta) = fs::metadata(p) {
            let len = meta.len();
            needed_bytes = needed_bytes.saturating_add(len);
            largest_bytes = largest_bytes.max(len);
        }
    }

    let required_space = match options.mode {
        PlaylistExportMode::Copy => needed_bytes,
        PlaylistExportMode::Move => largest_bytes,
    };
    if !has_enough_space(&options.dest_parent_dir, required_space, 0.05) {
        return Err(anyhow!(
            "Insufficient free disk space at {} to export set",
            options.dest_parent_dir.display()
        ));
    }

    let total = tracks.len() as u64;
    let mut moved_paths = HashMap::new();
    let mut moved_track_ids = Vec::new();
    let summary = export_single_playlist_tracks(
        &tracks,
        &safe_name,
        &options.dest_parent_dir,
        options.mode,
        options.prefix_track_numbers,
        options.write_m3u8,
        options.overwrite_existing,
        &mut moved_paths,
        &mut moved_track_ids,
        |idx, file_name| {
            on_progress(idx as u64, total, file_name);
        },
    )?;

    if options.mode == PlaylistExportMode::Move && !moved_track_ids.is_empty() {
        for id in &moved_track_ids {
            let _ = db.delete_track_by_id(*id);
        }
    }

    let mode_label = match options.mode {
        PlaylistExportMode::Copy => "Copied",
        PlaylistExportMode::Move => "Moved",
    };
    let msg = format!(
        "{mode_label} set \"{safe_name}\": {} exported, {} skipped, {} failed -> {}",
        summary.exported_count,
        summary.skipped_count,
        summary.failed_count,
        summary.export_dir.display()
    );
    let _ = db.log_activity(
        "info",
        "playlist_export",
        &msg,
        None,
        Some(&summary.export_dir),
        None,
    );

    on_progress(total, total, "Complete");
    Ok(summary)
}

/// Exports multiple playlists into individual `<dest_parent_dir>/<sanitized playlist_name>/` folders.
///
/// Deduplicates colliding sanitized folder names and handles shared tracks cleanly in `Move` mode.
pub fn export_playlists_batch<F>(
    db: &CatalogDb,
    options: &BatchPlaylistExportOptions,
    mut on_progress: F,
) -> Result<BatchPlaylistExportSummary>
where
    F: FnMut(u64, u64, &str),
{
    if options.playlists.is_empty() {
        return Err(anyhow!("No playlists selected for export"));
    }

    let mut used_names = HashSet::new();
    let mut resolved_items: Vec<(String, Vec<TrackRecord>)> = Vec::new();
    let mut skipped_empty = 0usize;

    let mut copy_bytes: u64 = 0;
    let mut move_largest_bytes: u64 = 0;
    let mut move_extra_dup_bytes: u64 = 0;
    let mut seen_track_ids = HashSet::new();
    let mut total_tracks: u64 = 0;

    for item in &options.playlists {
        let tracks = db.get_tracks_by_ids(&item.track_ids)?;
        if tracks.is_empty() {
            skipped_empty += 1;
            continue;
        }
        let folder_name = resolve_unique_folder_name(&item.playlist_name, &mut used_names);
        for t in &tracks {
            let len = fs::metadata(Path::new(&t.file_path))
                .map(|m| m.len())
                .unwrap_or(t.file_size);
            copy_bytes = copy_bytes.saturating_add(len);
            move_largest_bytes = move_largest_bytes.max(len);
            if !seen_track_ids.insert(t.id) {
                move_extra_dup_bytes = move_extra_dup_bytes.saturating_add(len);
            }
        }
        total_tracks = total_tracks.saturating_add(tracks.len() as u64);
        resolved_items.push((folder_name, tracks));
    }

    if resolved_items.is_empty() {
        return Err(anyhow!("Selected playlists have no tracks to export"));
    }

    let required_space = match options.mode {
        PlaylistExportMode::Copy => copy_bytes,
        PlaylistExportMode::Move => move_largest_bytes.saturating_add(move_extra_dup_bytes),
    };
    if !has_enough_space(&options.dest_parent_dir, required_space, 0.05) {
        return Err(anyhow!(
            "Insufficient free disk space at {} to export {} playlist(s)",
            options.dest_parent_dir.display(),
            resolved_items.len()
        ));
    }

    fs::create_dir_all(&options.dest_parent_dir).with_context(|| {
        format!(
            "Failed to create batch export directory {}",
            options.dest_parent_dir.display()
        )
    })?;

    let mut batch_summary = BatchPlaylistExportSummary {
        dest_parent_dir: options.dest_parent_dir.clone(),
        mode: Some(options.mode),
        playlists_skipped_empty: skipped_empty,
        ..Default::default()
    };

    let set_total = resolved_items.len();
    let mut completed_tracks = 0u64;
    let mut moved_paths = HashMap::new();
    let mut moved_track_ids = Vec::new();

    for (set_idx, (folder_name, tracks)) in resolved_items.iter().enumerate() {
        let one = export_single_playlist_tracks(
            tracks,
            folder_name,
            &options.dest_parent_dir,
            options.mode,
            options.prefix_track_numbers,
            options.write_m3u8,
            options.overwrite_existing,
            &mut moved_paths,
            &mut moved_track_ids,
            |_, file_name| {
                let label = format!("[{}/{} {folder_name}] {file_name}", set_idx + 1, set_total);
                on_progress(completed_tracks, total_tracks, &label);
                completed_tracks = completed_tracks.saturating_add(1);
            },
        )?;
        batch_summary.playlists_exported += 1;
        batch_summary.exported_count += one.exported_count;
        batch_summary.skipped_count += one.skipped_count;
        batch_summary.failed_count += one.failed_count;
        batch_summary.total_bytes = batch_summary.total_bytes.saturating_add(one.total_bytes);
        batch_summary.errors.extend(one.errors);
    }

    if options.mode == PlaylistExportMode::Move && !moved_track_ids.is_empty() {
        for id in &moved_track_ids {
            let _ = db.delete_track_by_id(*id);
        }
    }

    let mode_label = match options.mode {
        PlaylistExportMode::Copy => "Copied",
        PlaylistExportMode::Move => "Moved",
    };
    let msg = format!(
        "{mode_label} {} playlist(s): {} exported, {} skipped, {} failed -> {}",
        batch_summary.playlists_exported,
        batch_summary.exported_count,
        batch_summary.skipped_count,
        batch_summary.failed_count,
        options.dest_parent_dir.display()
    );
    let _ = db.log_activity(
        "info",
        "playlist_export_batch",
        &msg,
        None,
        Some(&options.dest_parent_dir),
        None,
    );

    on_progress(total_tracks, total_tracks, "Complete");
    Ok(batch_summary)
}

fn move_file_with_fallback(src: &Path, dst: &Path) -> std::io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            let expected_len = fs::metadata(src)?.len();
            let copied = fs::copy(src, dst)?;
            if copied != expected_len {
                let _ = fs::remove_file(dst);
                return Err(std::io::Error::other(
                    "Copied byte count did not match source file size",
                ));
            }
            fs::remove_file(src)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_numbered_export_filename_pads_two_and_three_digits() {
        assert_eq!(
            format_numbered_export_filename(1, 12, "Track A.mp3"),
            "01 - Track A.mp3"
        );
        assert_eq!(
            format_numbered_export_filename(9, 99, "Track Z.wav"),
            "09 - Track Z.wav"
        );
        assert_eq!(
            format_numbered_export_filename(7, 120, "Marathon.flac"),
            "007 - Marathon.flac"
        );
        assert_eq!(
            format_numbered_export_filename(120, 120, "Closer.mp3"),
            "120 - Closer.mp3"
        );
    }
}
