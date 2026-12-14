use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{anyhow, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::ai_detect::AiVerdict;
use crate::config::LibraryMode;
use crate::db::{file_mtime_epoch, normalize_db_path, CatalogDb, PlaylistSnapshot, TrackRecord};
use crate::dedupe::compute_blake3;
use crate::organizer::{delete_tracks, remove_empty_genre_dir_if_safe, safe_move_file};
use crate::regene::{rewrite_audio_tags, ReGenreDecision, TagEditPatch, TagFieldEdit};

pub const MAX_UNDO_HISTORY: usize = 50;

static NEXT_HISTORY_ID: AtomicU64 = AtomicU64::new(1);

pub fn next_history_id() -> u64 {
    NEXT_HISTORY_ID.fetch_add(1, Ordering::Relaxed)
}

pub fn now_history_timestamp() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItemSummary {
    pub id: u64,
    pub label: String,
    pub timestamp: String,
    pub affected_track_ids: Vec<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySnapshot {
    pub undo_stack: Vec<HistoryItemSummary>,
    pub redo_stack: Vec<HistoryItemSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagRestoreScope {
    None,
    GenreOnly,
    CommentOnly,
    AllFields,
}

#[derive(Debug, Clone)]
pub struct ProposalSnapshot {
    pub id: i64,
    pub track_id: i64,
    pub current_genre: String,
    pub proposed_genre: String,
    pub confidence: f32,
    pub runner_ups_json: String,
    pub analyzer_model: String,
    pub decision: ReGenreDecision,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct AiDetectionSnapshot {
    pub track_id: i64,
    pub ai_probability: f32,
    pub verdict: AiVerdict,
    pub tag_hint: Option<String>,
    pub evidence: String,
    pub analyzer_model: String,
    pub analyzed_at: String,
}

#[derive(Debug, Clone)]
pub struct DeletedTrackSnapshot {
    pub track: TrackRecord,
    pub regene_proposal: Option<ProposalSnapshot>,
    pub ai_detection: Option<AiDetectionSnapshot>,
    pub playlist_memberships: Vec<(i64, i64)>,
}

#[derive(Debug, Clone)]
pub enum UndoOp {
    TrackStateChange {
        before: Box<TrackRecord>,
        after: Box<TrackRecord>,
        tag_scope: TagRestoreScope,
        regene_before: Option<(i64, ReGenreDecision, String)>,
        regene_after: Option<(i64, ReGenreDecision, String)>,
    },
    ReGenreDecisionChange {
        changes: Vec<(i64, ReGenreDecision, ReGenreDecision)>,
    },
    AiIgnoreChange {
        before: Vec<AiDetectionSnapshot>,
        after: Vec<AiDetectionSnapshot>,
    },
    RecycleBinDelete {
        deleted: Vec<DeletedTrackSnapshot>,
    },
    PlaylistItemsChange {
        playlist_id: i64,
        before_track_ids: Vec<i64>,
        after_track_ids: Vec<i64>,
    },
    PlaylistMetaChange {
        playlist_id: i64,
        before_name: String,
        after_name: String,
        before_color: Option<String>,
        after_color: Option<String>,
    },
    PlaylistLifecycle {
        snapshot: PlaylistSnapshot,
        existed_before: bool,
    },
    PlaylistOrderChange {
        before_ids: Vec<i64>,
        after_ids: Vec<i64>,
    },
}

#[derive(Debug, Clone)]
pub struct UndoEntry {
    pub id: u64,
    pub label: String,
    pub timestamp: String,
    pub affected_track_ids: Vec<i64>,
    pub ops: Vec<UndoOp>,
}

impl UndoEntry {
    pub fn new(label: impl Into<String>, ops: Vec<UndoOp>) -> Self {
        let mut affected = BTreeSet::new();
        for op in &ops {
            match op {
                UndoOp::TrackStateChange { before, .. } => {
                    affected.insert(before.id);
                }
                UndoOp::ReGenreDecisionChange { .. } => {}
                UndoOp::AiIgnoreChange { before, .. } => {
                    for s in before {
                        affected.insert(s.track_id);
                    }
                }
                UndoOp::RecycleBinDelete { deleted } => {
                    for d in deleted {
                        affected.insert(d.track.id);
                    }
                }
                UndoOp::PlaylistItemsChange {
                    before_track_ids,
                    after_track_ids,
                    ..
                } => {
                    for &id in before_track_ids.iter().chain(after_track_ids.iter()) {
                        affected.insert(id);
                    }
                }
                UndoOp::PlaylistLifecycle { snapshot, .. } => {
                    for &id in &snapshot.track_ids {
                        affected.insert(id);
                    }
                }
                UndoOp::PlaylistMetaChange { .. } | UndoOp::PlaylistOrderChange { .. } => {}
            }
        }
        Self {
            id: next_history_id(),
            label: label.into(),
            timestamp: now_history_timestamp(),
            affected_track_ids: affected.into_iter().collect(),
            ops,
        }
    }

    pub fn summary(&self) -> HistoryItemSummary {
        HistoryItemSummary {
            id: self.id,
            label: self.label.clone(),
            timestamp: self.timestamp.clone(),
            affected_track_ids: self.affected_track_ids.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UndoRedoStack {
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
}

impl UndoRedoStack {
    pub fn push(&mut self, entry: UndoEntry) {
        if entry.ops.is_empty() {
            return;
        }
        self.redo_stack.clear();
        self.push_undo_without_clearing_redo(entry);
    }

    pub fn push_undo_without_clearing_redo(&mut self, entry: UndoEntry) {
        self.undo_stack.push(entry);
        if self.undo_stack.len() > MAX_UNDO_HISTORY {
            let drain = self.undo_stack.len() - MAX_UNDO_HISTORY;
            self.undo_stack.drain(0..drain);
        }
    }

    pub fn pop_undo(&mut self) -> Option<UndoEntry> {
        self.undo_stack.pop()
    }

    pub fn push_redo(&mut self, entry: UndoEntry) {
        self.redo_stack.push(entry);
        if self.redo_stack.len() > MAX_UNDO_HISTORY {
            let drain = self.redo_stack.len() - MAX_UNDO_HISTORY;
            self.redo_stack.drain(0..drain);
        }
    }

    pub fn pop_redo(&mut self) -> Option<UndoEntry> {
        self.redo_stack.pop()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn snapshot(&self) -> HistorySnapshot {
        HistorySnapshot {
            undo_stack: self.undo_stack.iter().map(UndoEntry::summary).collect(),
            redo_stack: self.redo_stack.iter().map(UndoEntry::summary).collect(),
        }
    }
}

fn opt_str_to_edit(val: Option<&str>) -> TagFieldEdit {
    match val {
        Some(s) if !s.trim().is_empty() => TagFieldEdit::Set(s.to_string()),
        _ => TagFieldEdit::Clear,
    }
}

fn opt_bpm_to_edit(val: Option<f64>) -> TagFieldEdit {
    match val {
        Some(v) if v.is_finite() => {
            if v.fract().abs() < 0.05 {
                TagFieldEdit::Set(format!("{v:.0}"))
            } else {
                TagFieldEdit::Set(format!("{v:.1}"))
            }
        }
        _ => TagFieldEdit::Clear,
    }
}

fn build_restore_tag_patch(target: &TrackRecord, scope: TagRestoreScope) -> TagEditPatch {
    match scope {
        TagRestoreScope::None => TagEditPatch::default(),
        TagRestoreScope::GenreOnly => TagEditPatch {
            genre: opt_str_to_edit(target.raw_tag_genre.as_deref()),
            ..Default::default()
        },
        TagRestoreScope::CommentOnly => TagEditPatch {
            comment: opt_str_to_edit(target.comment.as_deref()),
            ..Default::default()
        },
        TagRestoreScope::AllFields => TagEditPatch {
            genre: opt_str_to_edit(target.raw_tag_genre.as_deref()),
            artist: opt_str_to_edit(target.artist.as_deref()),
            title: opt_str_to_edit(target.title.as_deref()),
            album: opt_str_to_edit(target.album.as_deref()),
            bpm: opt_bpm_to_edit(target.bpm),
            musical_key: opt_str_to_edit(target.musical_key.as_deref()),
            comment: opt_str_to_edit(target.comment.as_deref()),
        },
    }
}

fn apply_track_state_transition(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    mode: LibraryMode,
    from: &TrackRecord,
    to: &TrackRecord,
    tag_scope: TagRestoreScope,
    regene_target: Option<&(i64, ReGenreDecision, String)>,
) -> Result<()> {
    let from_path = PathBuf::from(&from.file_path);
    let to_path = PathBuf::from(&to.file_path);

    let active_path = if mode == LibraryMode::Organizer && from_path != to_path {
        if to_path.is_file() {
            to_path.clone()
        } else if from_path.is_file() {
            if let Some(parent) = to_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let src_size = fs::metadata(&from_path)
                .map(|m| m.len())
                .unwrap_or(from.file_size);
            let src_hash = compute_blake3(&from_path)
                .ok()
                .or_else(|| from.blake3_hash.clone());
            safe_move_file(&from_path, &to_path, src_size, src_hash.as_deref())?;
            if let (Some(out_dir), Some(vacated)) = (output_dir, from_path.parent()) {
                let _ = remove_empty_genre_dir_if_safe(vacated, out_dir);
            }
            to_path.clone()
        } else {
            return Err(anyhow!(
                "Source file missing for undo/redo move: {}",
                from_path.display()
            ));
        }
    } else if from_path.is_file() {
        from_path.clone()
    } else if to_path.is_file() {
        to_path.clone()
    } else {
        return Err(anyhow!(
            "Audio file missing on disk: {}",
            to_path.display()
        ));
    };

    let patch = build_restore_tag_patch(to, tag_scope);
    if !patch.is_empty() {
        rewrite_audio_tags(&active_path, &patch)?;
    }

    let disk_size = fs::metadata(&active_path)
        .map(|m| m.len())
        .unwrap_or(to.file_size);
    let disk_mtime = file_mtime_epoch(&active_path).or(to.file_mtime);
    let disk_hash = compute_blake3(&active_path)
        .ok()
        .or_else(|| to.blake3_hash.clone());

    let mut adjusted_to = to.clone();
    adjusted_to.file_path = active_path.to_string_lossy().to_string();
    if let Some(name) = active_path.file_name().and_then(|n| n.to_str()) {
        adjusted_to.file_name = name.to_string();
    }
    db.restore_track_state(&adjusted_to, disk_size, disk_mtime, disk_hash.as_deref())?;

    if let Some((pid, ref dec, ref prop_genre)) = regene_target {
        db.restore_regene_proposal_decision_and_genre(*pid, dec, prop_genre)?;
    }
    Ok(())
}

/// Parses a Windows `$Recycle.Bin` `$I*` metadata file (version 1 or 2) into
/// `(deletion_filetime, original_path)`.
pub(crate) fn parse_windows_recycle_i_file(bytes: &[u8]) -> Option<(u64, PathBuf)> {
    if bytes.len() < 28 {
        return None;
    }
    let version = u64::from_le_bytes(bytes[0..8].try_into().ok()?);
    let filetime = u64::from_le_bytes(bytes[16..24].try_into().ok()?);

    let path_str = match version {
        2 => {
            let char_len = u32::from_le_bytes(bytes[24..28].try_into().ok()?) as usize;
            let mut units: Vec<u16> = bytes[28..]
                .as_chunks::<2>()
                .0
                .iter()
                .take(char_len)
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            while units.last() == Some(&0) {
                units.pop();
            }
            String::from_utf16_lossy(&units)
        }
        1 => {
            let units: Vec<u16> = bytes[24..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|&u| u != 0)
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => return None,
    };

    if path_str.is_empty() {
        None
    } else {
        Some((filetime, PathBuf::from(path_str)))
    }
}

#[cfg(target_os = "windows")]
fn drive_recycle_bin_root(path: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    match path.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                Some(PathBuf::from(format!("{}:\\$Recycle.Bin", d as char)))
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(target_os = "windows")]
fn restore_files_from_ntfs_recycle_bin(paths: &[PathBuf]) -> Result<()> {
    let mut needed: HashMap<String, PathBuf> = HashMap::new();
    let mut bin_roots: BTreeSet<PathBuf> = BTreeSet::new();
    for p in paths {
        if !p.is_file() {
            needed.insert(normalize_db_path(p), p.clone());
            if let Some(root) = drive_recycle_bin_root(p) {
                bin_roots.insert(root);
            }
        }
    }
    if needed.is_empty() {
        return Ok(());
    }

    let mut best_by_key: HashMap<String, (u64, PathBuf, PathBuf)> = HashMap::new();
    for bin_root in bin_roots {
        let Ok(sid_dirs) = fs::read_dir(&bin_root) else {
            continue;
        };
        for sid_entry in sid_dirs.flatten() {
            let sid_dir = sid_entry.path();
            if !sid_dir.is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&sid_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name_os = entry.file_name();
                let name = name_os.to_string_lossy();
                if name.len() <= 2 || (!name.starts_with("$I") && !name.starts_with("$i")) {
                    continue;
                }
                let i_path = entry.path();
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if meta.len() > 8192 {
                    continue;
                }
                let Ok(bytes) = fs::read(&i_path) else {
                    continue;
                };
                let Some((filetime, orig_path)) = parse_windows_recycle_i_file(&bytes) else {
                    continue;
                };
                let key = normalize_db_path(&orig_path);
                if !needed.contains_key(&key) {
                    continue;
                }
                let r_path = sid_dir.join(format!("$R{}", &name[2..]));
                if !r_path.is_file() {
                    continue;
                }
                match best_by_key.get(&key) {
                    Some((prev_ft, _, _)) if *prev_ft >= filetime => {}
                    _ => {
                        best_by_key.insert(key, (filetime, i_path, r_path));
                    }
                }
            }
        }
    }

    for (key, target_path) in needed {
        if let Some((_, i_path, r_path)) = best_by_key.remove(&key) {
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::rename(&r_path, &target_path).is_err() {
                let size = fs::metadata(&r_path).map(|m| m.len()).unwrap_or(0);
                safe_move_file(&r_path, &target_path, size, None)?;
            }
            let _ = fs::remove_file(&i_path);
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn restore_files_from_recycle_bin(paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }

    let mut primary_err: Option<String> = None;
    match trash::os_limited::list() {
        Ok(items) => {
            let mut best_by_key: HashMap<String, trash::TrashItem> = HashMap::new();
            for item in items {
                let key = normalize_db_path(&item.original_path());
                match best_by_key.get(&key) {
                    Some(prev) if prev.time_deleted >= item.time_deleted => {}
                    _ => {
                        best_by_key.insert(key, item);
                    }
                }
            }

            let mut to_restore = Vec::new();
            for p in paths {
                if p.is_file() {
                    continue;
                }
                let key = normalize_db_path(p);
                if let Some(item) = best_by_key.remove(&key) {
                    if let Some(parent) = p.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    to_restore.push(item);
                }
            }

            if !to_restore.is_empty() {
                if let Err(e) = trash::os_limited::restore_all(to_restore) {
                    primary_err = Some(format!("Shell restore failed: {e}"));
                }
            }
        }
        Err(e) => {
            primary_err = Some(format!("Shell Recycle Bin enumeration failed: {e}"));
        }
    }

    let remaining: Vec<PathBuf> = paths.iter().filter(|p| !p.is_file()).cloned().collect();
    if !remaining.is_empty() {
        if let Err(e) = restore_files_from_ntfs_recycle_bin(&remaining) {
            primary_err = Some(match primary_err {
                Some(prev) => format!("{prev}; NTFS fallback error: {e}"),
                None => format!("NTFS fallback error: {e}"),
            });
        }
    }

    let missing: Vec<String> = paths
        .iter()
        .filter(|p| !p.is_file())
        .map(|p| p.display().to_string())
        .collect();
    if !missing.is_empty() {
        let mut msg = format!("File(s) no longer present in Recycle Bin: {}", missing.join(", "));
        if let Some(err) = primary_err {
            msg.push_str(&format!(" ({err})"));
        }
        return Err(anyhow!(msg));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn restore_files_from_recycle_bin(_paths: &[PathBuf]) -> Result<()> {
    Err(anyhow!(
        "Recycle Bin restore is only supported on Windows"
    ))
}

fn apply_recycle_bin_undo(db: &CatalogDb, deleted: &[DeletedTrackSnapshot]) -> (usize, usize, Vec<String>) {
    let mut errors = Vec::new();
    let expected_paths: Vec<PathBuf> = deleted
        .iter()
        .map(|d| PathBuf::from(&d.track.file_path))
        .collect();
    if let Err(err) = restore_files_from_recycle_bin(&expected_paths) {
        errors.push(format!("{err}"));
    }

    let mut applied = 0usize;
    let mut failed = 0usize;
    for snap in deleted {
        let p = Path::new(&snap.track.file_path);
        if !p.is_file() {
            failed += 1;
            continue;
        }
        match db.restore_deleted_track(&snap.track) {
            Ok(()) => {
                if let Some(ref prop) = snap.regene_proposal {
                    let _ = db.restore_regene_proposal_snapshot(prop);
                }
                if let Some(ref ai) = snap.ai_detection {
                    let _ = db.restore_ai_detection_snapshot(ai);
                }
                if !snap.playlist_memberships.is_empty() {
                    let _ = db.restore_playlist_memberships(snap.track.id, &snap.playlist_memberships);
                }
                applied += 1;
            }
            Err(err) => {
                failed += 1;
                errors.push(format!("DB restore failed for {}: {err}", snap.track.file_name));
            }
        }
    }
    (applied, failed, errors)
}

/// Applies an `UndoEntry` backwards (Undo, `is_redo == false`) or forwards (Redo, `is_redo == true`).
/// Returns `(applied_count, failed_count, errors)`.
pub fn apply_undo_entry(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    mode: LibraryMode,
    entry: &UndoEntry,
    is_redo: bool,
) -> (usize, usize, Vec<String>) {
    let mut applied = 0usize;
    let mut failed = 0usize;
    let mut errors = Vec::new();

    let ops_iter: Box<dyn Iterator<Item = &UndoOp>> = if is_redo {
        Box::new(entry.ops.iter())
    } else {
        Box::new(entry.ops.iter().rev())
    };

    for op in ops_iter {
        match op {
            UndoOp::TrackStateChange {
                before,
                after,
                tag_scope,
                regene_before,
                regene_after,
            } => {
                let (from, to, regene_target): (&TrackRecord, &TrackRecord, _) = if is_redo {
                    (before, after, regene_after.as_ref())
                } else {
                    (after, before, regene_before.as_ref())
                };
                match apply_track_state_transition(
                    db,
                    output_dir,
                    mode,
                    from,
                    to,
                    *tag_scope,
                    regene_target,
                ) {
                    Ok(()) => applied += 1,
                    Err(err) => {
                        failed += 1;
                        errors.push(format!("{}: {err}", to.file_name));
                    }
                }
            }
            UndoOp::ReGenreDecisionChange { changes } => {
                for (pid, before_dec, after_dec) in changes {
                    let target = if is_redo { after_dec } else { before_dec };
                    match db.set_regene_decision(*pid, target) {
                        Ok(()) => applied += 1,
                        Err(err) => {
                            failed += 1;
                            errors.push(format!("Proposal #{pid}: {err}"));
                        }
                    }
                }
            }
            UndoOp::AiIgnoreChange { before, after } => {
                let snaps = if is_redo { after } else { before };
                for snap in snaps {
                    match db.restore_ai_detection_snapshot(snap) {
                        Ok(()) => applied += 1,
                        Err(err) => {
                            failed += 1;
                            errors.push(format!("AI row #{}: {err}", snap.track_id));
                        }
                    }
                }
            }
            UndoOp::RecycleBinDelete { deleted } => {
                if is_redo {
                    let ids: Vec<i64> = deleted.iter().map(|d| d.track.id).collect();
                    let results = delete_tracks(db, &ids, false);
                    for r in results {
                        if r.success {
                            applied += 1;
                        } else {
                            failed += 1;
                            if let Some(err) = r.error {
                                errors.push(err);
                            }
                        }
                    }
                } else {
                    let (a, f, errs) = apply_recycle_bin_undo(db, deleted);
                    applied += a;
                    failed += f;
                    errors.extend(errs);
                }
            }
            UndoOp::PlaylistItemsChange {
                playlist_id,
                before_track_ids,
                after_track_ids,
            } => {
                let target_ids = if is_redo {
                    after_track_ids
                } else {
                    before_track_ids
                };
                match db.save_playlist_items(*playlist_id, target_ids) {
                    Ok(()) => applied += target_ids.len().max(1),
                    Err(err) => {
                        failed += 1;
                        errors.push(format!("Playlist #{playlist_id} items: {err}"));
                    }
                }
            }
            UndoOp::PlaylistMetaChange {
                playlist_id,
                before_name,
                after_name,
                before_color,
                after_color,
            } => {
                let (target_name, from_name, target_color, from_color) = if is_redo {
                    (after_name, before_name, after_color, before_color)
                } else {
                    (before_name, after_name, before_color, after_color)
                };
                if target_name != from_name {
                    match db.rename_playlist(*playlist_id, target_name) {
                        Ok(()) => applied += 1,
                        Err(err) => {
                            failed += 1;
                            errors.push(format!("Playlist #{playlist_id} rename: {err}"));
                        }
                    }
                }
                if target_color != from_color {
                    match db.set_playlist_color(*playlist_id, target_color.as_deref()) {
                        Ok(()) => applied += 1,
                        Err(err) => {
                            failed += 1;
                            errors.push(format!("Playlist #{playlist_id} color: {err}"));
                        }
                    }
                }
            }
            UndoOp::PlaylistLifecycle {
                snapshot,
                existed_before,
            } => {
                let should_exist = if is_redo {
                    !*existed_before
                } else {
                    *existed_before
                };
                if should_exist {
                    match db.restore_playlist_snapshot(snapshot) {
                        Ok(_) => applied += snapshot.track_ids.len().max(1),
                        Err(err) => {
                            failed += 1;
                            errors.push(format!("Restore playlist \"{}\": {err}", snapshot.name));
                        }
                    }
                } else {
                    match db.delete_playlist(snapshot.id) {
                        Ok(()) => applied += 1,
                        Err(err) => {
                            failed += 1;
                            errors.push(format!("Delete playlist \"{}\": {err}", snapshot.name));
                        }
                    }
                }
            }
            UndoOp::PlaylistOrderChange {
                before_ids,
                after_ids,
            } => {
                let target = if is_redo { after_ids } else { before_ids };
                match db.reorder_playlists(target) {
                    Ok(()) => applied += 1,
                    Err(err) => {
                        failed += 1;
                        errors.push(format!("Playlist reorder: {err}"));
                    }
                }
            }
        }
    }

    let action_kind = if is_redo { "redo" } else { "undo" };
    let verb = if is_redo { "Redo" } else { "Undo" };
    let _ = db.log_activity(
        if failed == 0 { "info" } else { "warn" },
        action_kind,
        &format!(
            "{verb}: {} (applied: {applied}, failed: {failed})",
            entry.label
        ),
        None,
        None,
        None,
    );

    (applied, failed, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_op(pid: i64) -> UndoOp {
        UndoOp::ReGenreDecisionChange {
            changes: vec![(pid, ReGenreDecision::Pending, ReGenreDecision::Approved)],
        }
    }

    #[test]
    fn undo_redo_stack_caps_history_and_clears_redo_on_new_push() {
        let mut stack = UndoRedoStack::default();
        for i in 1..=(MAX_UNDO_HISTORY + 5) {
            stack.push(UndoEntry::new(format!("Step {i}"), vec![dummy_op(i as i64)]));
        }
        let snap = stack.snapshot();
        assert_eq!(snap.undo_stack.len(), MAX_UNDO_HISTORY);
        assert_eq!(snap.undo_stack.first().unwrap().label, "Step 6");
        assert_eq!(
            snap.undo_stack.last().unwrap().label,
            format!("Step {}", MAX_UNDO_HISTORY + 5)
        );
        assert!(snap.redo_stack.is_empty());

        let undone = stack.pop_undo().unwrap();
        stack.push_redo(undone);
        assert_eq!(stack.snapshot().redo_stack.len(), 1);

        // New action clears redo stack
        stack.push(UndoEntry::new("Fresh Action", vec![dummy_op(999)]));
        assert!(stack.snapshot().redo_stack.is_empty());
    }

    #[test]
    fn parse_windows_recycle_i_file_supports_v1_and_v2_headers() {
        let path = r"C:\Music\House\track.mp3";
        let utf16: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

        // Version 2 header: 8B version, 8B size, 8B filetime, 4B char_len, UTF-16LE path
        let mut v2 = Vec::new();
        v2.extend_from_slice(&2u64.to_le_bytes());
        v2.extend_from_slice(&4096u64.to_le_bytes());
        v2.extend_from_slice(&133_500_000_000_000_000u64.to_le_bytes());
        v2.extend_from_slice(&(utf16.len() as u32).to_le_bytes());
        for u in &utf16 {
            v2.extend_from_slice(&u.to_le_bytes());
        }
        let (ft2, parsed2) = parse_windows_recycle_i_file(&v2).unwrap();
        assert_eq!(ft2, 133_500_000_000_000_000);
        assert_eq!(parsed2, PathBuf::from(path));

        // Version 1 header: 8B version, 8B size, 8B filetime, fixed UTF-16LE path at offset 24
        let mut v1 = Vec::new();
        v1.extend_from_slice(&1u64.to_le_bytes());
        v1.extend_from_slice(&4096u64.to_le_bytes());
        v1.extend_from_slice(&99_000_000u64.to_le_bytes());
        for u in &utf16 {
            v1.extend_from_slice(&u.to_le_bytes());
        }
        v1.resize(24 + 520, 0);
        let (ft1, parsed1) = parse_windows_recycle_i_file(&v1).unwrap();
        assert_eq!(ft1, 99_000_000);
        assert_eq!(parsed1, PathBuf::from(path));

        assert!(parse_windows_recycle_i_file(&[0u8; 10]).is_none());
    }
}
