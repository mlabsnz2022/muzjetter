use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{Color32, Pos2, RichText, Rounding, ScrollArea, Stroke, Ui, Vec2};
use muz_core::{
    camelot_compatibility, format_camelot, parse_camelot_key, sanitize_windows_folder_name,
    AppConfig, BatchPlaylistExportItem, BatchPlaylistExportOptions, CamelotKey, CatalogDb,
    EngineCommand, EngineHandle, KeyMatchLevel, PlaylistExportMode, PlaylistExportOptions,
    PlaylistSummary, TrackRecord, UndoEntry, UndoOp,
};

use crate::audio::{
    next_track_index_after_delete, shift_digit_seek_fraction, AudioPlayer, PlaybackQueueItem,
    PlaybackSource,
};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_red, best_text_on_fill, bg_elevated,
    border_subtle, context_menu_frame, format_bytes, full_width_card, is_set_builder_focused,
    list_text_secondary_size, list_text_size, paint_ui_icon, palette, set_set_builder_focused,
    status_pill, styled_tab_button, text_muted, text_primary, tint_surface, ui_icon_button, UiIcon,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::genre_ui::genre_color;
use crate::views::selection::MultiSelectState;

#[derive(Debug, Clone)]
pub struct TrackDragPayload {
    pub track_ids: Vec<i64>,
    pub label: String,
    pub from_playlist_id: Option<i64>,
}

/// Payload carried while dragging a playlist card inside the Playlists overview to reorder.
#[derive(Debug, Clone)]
pub struct PlaylistReorderDragPayload {
    pub playlist_id: i64,
    pub name: String,
    pub color: Color32,
}

/// Maps number keys `1..=9` to playlist indices `0..=8` and `0` to index `9`.
pub fn digit_slot_for_key(key: egui::Key) -> Option<usize> {
    match key {
        egui::Key::Num1 => Some(0),
        egui::Key::Num2 => Some(1),
        egui::Key::Num3 => Some(2),
        egui::Key::Num4 => Some(3),
        egui::Key::Num5 => Some(4),
        egui::Key::Num6 => Some(5),
        egui::Key::Num7 => Some(6),
        egui::Key::Num8 => Some(7),
        egui::Key::Num9 => Some(8),
        egui::Key::Num0 => Some(9),
        _ => None,
    }
}

/// Pure helper computing a new ordered slice of playlist IDs when dragging `from_idx`
/// to `insert_before` (`0..=ids.len()`). Returns `None` if order is unchanged.
pub fn compute_playlist_reorder(
    ids: &[i64],
    from_idx: usize,
    insert_before: usize,
) -> Option<Vec<i64>> {
    if from_idx >= ids.len() || insert_before > ids.len() {
        return None;
    }
    if insert_before == from_idx || insert_before == from_idx + 1 {
        return None;
    }
    let mut reordered = ids.to_vec();
    let item = reordered.remove(from_idx);
    let target = if insert_before > from_idx {
        insert_before - 1
    } else {
        insert_before
    };
    reordered.insert(target, item);
    Some(reordered)
}

pub fn start_track_drag(ctx: &egui::Context, track_ids: Vec<i64>, primary_label: &str) {
    start_track_drag_with_source(ctx, track_ids, primary_label, None);
}

pub fn start_track_drag_with_source(
    ctx: &egui::Context,
    track_ids: Vec<i64>,
    primary_label: &str,
    from_playlist_id: Option<i64>,
) {
    if track_ids.is_empty() {
        return;
    }
    let label = if track_ids.len() == 1 {
        primary_label.to_string()
    } else {
        format!("{} tracks", track_ids.len())
    };
    egui::DragAndDrop::set_payload(
        ctx,
        TrackDragPayload {
            track_ids,
            label,
            from_playlist_id,
        },
    );
}

pub fn render_track_drag_ghost(ctx: &egui::Context) {
    let Some(payload) = egui::DragAndDrop::payload::<TrackDragPayload>(ctx) else {
        return;
    };
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()))
    else {
        return;
    };

    let fill = accent_cyan();
    let fg = best_text_on_fill(fill);
    egui::Area::new(egui::Id::new("global_track_drag_ghost"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos + egui::vec2(14.0, 12.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(fill)
                .stroke(Stroke::new(1.5_f32, palette().bg_surface))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                        paint_ui_icon(ui.painter(), UiIcon::Headphones, icon_rect.center(), 0.9, fg);
                        ui.label(
                            RichText::new(&payload.label)
                                .size(12.0)
                                .strong()
                                .color(fg),
                        );
                    });
                });
        });
}

const PLAYLIST_SWATCHES: [&str; 10] = [
    "#22D3EE", // Cyan
    "#34D399", // Emerald
    "#A78BFA", // Purple
    "#FBBF24", // Amber
    "#FB7185", // Rose
    "#38BDF8", // Sky
    "#A3E635", // Lime
    "#FB923C", // Orange
    "#F472B6", // Pink
    "#818CF8", // Indigo
];

/// Parses `#RRGGBB` / `RRGGBB` hex color strings.
pub fn parse_hex_rgb(raw: &str) -> Option<Color32> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

pub fn format_hex_rgb(col: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", col.r(), col.g(), col.b())
}

/// Resolves a playlist's display color: custom `color_hex` if valid, otherwise a distinct
/// deterministic color from the active theme & extended DJ crate palette.
pub fn playlist_display_color(pl: &PlaylistSummary) -> Color32 {
    if let Some(ref hex) = pl.color_hex {
        if let Some(col) = parse_hex_rgb(hex) {
            return col;
        }
    }
    let p = palette();
    let idx = (pl.id.unsigned_abs() as usize).wrapping_mul(3);
    let slot = idx % (p.genre_palette.len() + 2);
    if slot < p.genre_palette.len() {
        p.genre_palette[slot]
    } else if slot == p.genre_palette.len() {
        p.accent_orange
    } else {
        p.accent_pink
    }
}

pub struct PlaylistTrackContextMenu {
    pub pos: Pos2,
    pub target_ids: Vec<i64>,
    pub primary_idx: usize,
    pub primary_track_id: i64,
    pub primary_label: String,
    pub primary_path: String,
    pub primary_duration: Option<f64>,
    pub copy_submenu_open: bool,
    pub move_submenu_open: bool,
    pub just_opened: bool,
}

pub struct PlaylistOverviewContextMenu {
    pub pos: Pos2,
    pub playlist: PlaylistSummary,
    pub picker_rgb: [u8; 3],
    pub hex_input: String,
    pub just_opened: bool,
}

pub struct PlaylistViewState {
    pub active_playlist_id: Option<i64>,
    pub active_name: String,
    pub name_edit_buf: String,
    pub focus_name_requested: bool,
    pub draft_track_ids: Vec<i64>,
    pub auto_loaded: bool,
    pub selection: MultiSelectState,
    pub focused_overview_playlist_id: Option<i64>,
    pub pending_scroll_row: Option<usize>,
    pub pending_autoplay_focus_id: Option<i64>,
    pub dragging_reorder_idx: Option<usize>,
    pub dragging_playlist_idx: Option<usize>,
    pub spring_hover_playlists_at: Option<Instant>,
    pub track_context_menu: Option<PlaylistTrackContextMenu>,
    pub overview_context_menu: Option<PlaylistOverviewContextMenu>,
    pub save_as_open: bool,
    pub save_as_input: String,
    pub new_playlist_input: String,
    pub confirm_delete_id: Option<i64>,
    pub export_modal_open: bool,
    pub export_mode: PlaylistExportMode,
    pub export_custom_dir: Option<PathBuf>,
    pub export_overwrite: bool,
    pub export_move_confirmed: bool,
    pub export_batch_playlist_ids: Option<Vec<i64>>,
    pub overview_multi_select: bool,
    pub overview_checked_ids: HashSet<i64>,
    pub overview_last_checked_id: Option<i64>,
    pub last_deleted_playlist_id: Option<i64>,
    pub status_banner: Option<String>,
    pub last_exported_dir: Option<PathBuf>,
}

impl Default for PlaylistViewState {
    fn default() -> Self {
        Self {
            active_playlist_id: None,
            active_name: "New Set".to_string(),
            name_edit_buf: "New Set".to_string(),
            focus_name_requested: false,
            draft_track_ids: Vec::new(),
            auto_loaded: false,
            selection: MultiSelectState::default(),
            focused_overview_playlist_id: None,
            pending_scroll_row: None,
            pending_autoplay_focus_id: None,
            dragging_reorder_idx: None,
            dragging_playlist_idx: None,
            spring_hover_playlists_at: None,
            track_context_menu: None,
            overview_context_menu: None,
            save_as_open: false,
            save_as_input: String::new(),
            new_playlist_input: String::new(),
            confirm_delete_id: None,
            export_modal_open: false,
            export_mode: PlaylistExportMode::Copy,
            export_custom_dir: None,
            export_overwrite: false,
            export_move_confirmed: false,
            export_batch_playlist_ids: None,
            overview_multi_select: false,
            overview_checked_ids: HashSet::new(),
            overview_last_checked_id: None,
            last_deleted_playlist_id: None,
            status_banner: None,
            last_exported_dir: None,
        }
    }
}

impl PlaylistViewState {
    /// Appends track IDs in order, skipping duplicates already in the set.
    /// Returns `(added_count, skipped_dupes)`.
    pub fn add_tracks(&mut self, ids: &[i64]) -> (usize, usize) {
        let mut existing: HashSet<i64> = self.draft_track_ids.iter().copied().collect();
        let mut added = 0usize;
        let mut skipped = 0usize;
        for &id in ids {
            if existing.insert(id) {
                self.draft_track_ids.push(id);
                added += 1;
            } else {
                skipped += 1;
            }
        }
        (added, skipped)
    }

    /// Appends track IDs and immediately persists to SQLite (auto-creating a saved
    /// playlist if none is active yet).
    pub fn add_tracks_and_persist(
        &mut self,
        db: &CatalogDb,
        playlists: &[PlaylistSummary],
        ids: &[i64],
    ) -> (usize, usize) {
        let (added, skipped) = self.add_tracks(ids);
        if added > 0 {
            self.persist_active_playlist(db, playlists);
        }
        (added, skipped)
    }

    /// Inserts new track IDs at `insert_at`, skipping duplicates, then persists to SQLite.
    pub fn insert_tracks_at_and_persist(
        &mut self,
        db: &CatalogDb,
        playlists: &[PlaylistSummary],
        ids: &[i64],
        insert_at: usize,
    ) -> (usize, usize) {
        let mut existing: HashSet<i64> = self.draft_track_ids.iter().copied().collect();
        let mut pos = insert_at.min(self.draft_track_ids.len());
        let mut added = 0usize;
        let mut skipped = 0usize;
        for &id in ids {
            if existing.insert(id) {
                self.draft_track_ids.insert(pos, id);
                pos += 1;
                added += 1;
            } else {
                skipped += 1;
            }
        }
        if added > 0 {
            self.persist_active_playlist(db, playlists);
        }
        (added, skipped)
    }

    pub fn persist_active_playlist(&mut self, db: &CatalogDb, playlists: &[PlaylistSummary]) {
        if let Some(pid) = self.active_playlist_id {
            if let Err(err) = db.save_playlist_items(pid, &self.draft_track_ids) {
                self.status_banner = Some(format!("Playlist save failed: {err}"));
            }
        } else if !self.draft_track_ids.is_empty() {
            let name = unique_playlist_name_for_save(&self.active_name, playlists);
            match db.create_playlist(&name, &self.draft_track_ids) {
                Ok(new_id) => {
                    self.active_playlist_id = Some(new_id);
                    self.active_name = name.clone();
                    self.name_edit_buf = name;
                    self.auto_loaded = true;
                }
                Err(err) => {
                    self.status_banner = Some(format!("Playlist create failed: {err}"));
                }
            }
        }
    }

    pub fn load_playlist(&mut self, db: &CatalogDb, pl: &PlaylistSummary) -> bool {
        match db.get_playlist_tracks(pl.id) {
            Ok(loaded) => {
                self.active_playlist_id = Some(pl.id);
                self.active_name = pl.name.clone();
                self.name_edit_buf = pl.name.clone();
                self.draft_track_ids = loaded.iter().map(|t| t.id).collect();
                self.selection.retain_visible(&self.draft_track_ids);
                self.focused_overview_playlist_id = Some(pl.id);
                self.auto_loaded = true;
                true
            }
            Err(err) => {
                self.status_banner = Some(format!("Failed loading set: {err}"));
                false
            }
        }
    }

    pub fn ensure_loaded_from_db(&mut self, db: &CatalogDb, playlists: &[PlaylistSummary]) {
        if !self.auto_loaded {
            self.auto_loaded = true;
            if self.active_playlist_id.is_none() && self.draft_track_ids.is_empty() {
                if let Some(first) = playlists.first() {
                    let _ = self.load_playlist(db, first);
                }
            }
        }
    }

    pub fn move_item_up(&mut self, idx: usize) {
        if idx > 0 && idx < self.draft_track_ids.len() {
            self.draft_track_ids.swap(idx, idx - 1);
        }
    }

    pub fn move_item_down(&mut self, idx: usize) {
        if idx + 1 < self.draft_track_ids.len() {
            self.draft_track_ids.swap(idx, idx + 1);
        }
    }

    /// Moves track at `from_idx` so it lands cleanly before `insert_before_idx` (in pre-removal coordinates).
    pub fn move_item_to(&mut self, from_idx: usize, insert_before_idx: usize) -> bool {
        let len = self.draft_track_ids.len();
        if from_idx >= len {
            return false;
        }
        let clamped_target = insert_before_idx.min(len);
        if clamped_target == from_idx || clamped_target == from_idx + 1 {
            return false;
        }
        let item = self.draft_track_ids.remove(from_idx);
        let dest = if from_idx < clamped_target {
            clamped_target - 1
        } else {
            clamped_target
        };
        self.draft_track_ids.insert(dest, item);
        true
    }

    #[cfg(test)]
    pub fn remove_item(&mut self, idx: usize) {
        if idx < self.draft_track_ids.len() {
            let removed_id = self.draft_track_ids.remove(idx);
            self.selection.checked_ids.remove(&removed_id);
            self.selection.highlighted_ids.remove(&removed_id);
        }
    }

    pub fn remove_track_ids(&mut self, ids: &[i64]) {
        if ids.is_empty() {
            return;
        }
        let remove_set: HashSet<i64> = ids.iter().copied().collect();
        self.draft_track_ids.retain(|id| !remove_set.contains(id));
        self.selection.retain_visible(&self.draft_track_ids);
    }

    pub fn clear_items(&mut self) {
        self.draft_track_ids.clear();
        self.selection.clear_checked();
        self.selection.clear_highlight();
    }

    pub fn sort_by_bpm(&mut self, draft_tracks: &[TrackRecord]) {
        if draft_tracks.len() < 2 {
            return;
        }
        let mut indexed: Vec<(usize, &TrackRecord)> = draft_tracks.iter().enumerate().collect();
        indexed.sort_by(|(ia, a), (ib, b)| {
            let ord = match (a.bpm, b.bpm) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            ord.then_with(|| ia.cmp(ib))
        });
        let new_order: Vec<i64> = indexed.into_iter().map(|(_, t)| t.id).collect();
        if new_order != self.draft_track_ids {
            self.draft_track_ids = new_order;
        }
    }

    /// Sorts tracks cleanly around the Camelot Wheel (`1A, 1B, 2A, ... 12B`), tracks without keys last.
    pub fn sort_by_camelot_key(&mut self, draft_tracks: &[TrackRecord]) {
        if draft_tracks.len() < 2 {
            return;
        }
        let mut indexed: Vec<(usize, Option<CamelotKey>, &TrackRecord)> = draft_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (i, t.musical_key.as_deref().and_then(parse_camelot_key), t))
            .collect();
        indexed.sort_by(|(ia, ka, _), (ib, kb, _)| {
            let key_ord = match (ka, kb) {
                (Some(a), Some(b)) => a
                    .number
                    .cmp(&b.number)
                    .then_with(|| (a.letter as u8).cmp(&(b.letter as u8))),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            key_ord.then_with(|| ia.cmp(ib))
        });
        let new_order: Vec<i64> = indexed.into_iter().map(|(_, _, t)| t.id).collect();
        if new_order != self.draft_track_ids {
            self.draft_track_ids = new_order;
        }
    }

    /// Orders tracks greedily starting from the anchor track (focused or lowest BPM) to minimize
    /// consecutive BPM jumps and harmonic key clashes.
    pub fn sort_by_smart_dj_flow(&mut self, draft_tracks: &[TrackRecord]) {
        if draft_tracks.len() < 3 {
            self.sort_by_bpm(draft_tracks);
            return;
        }
        let keys: Vec<Option<CamelotKey>> = draft_tracks
            .iter()
            .map(|t| t.musical_key.as_deref().and_then(parse_camelot_key))
            .collect();

        let start_idx = self
            .selection
            .focused_id()
            .and_then(|fid| draft_tracks.iter().position(|t| t.id == fid))
            .or_else(|| {
                draft_tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.bpm.is_some())
                    .min_by(|(_, a), (_, b)| a.bpm.unwrap().total_cmp(&b.bpm.unwrap()))
                    .map(|(i, _)| i)
            })
            .unwrap_or(0);

        let n = draft_tracks.len();
        let mut used = vec![false; n];
        let mut order = Vec::with_capacity(n);
        used[start_idx] = true;
        order.push(start_idx);

        while order.len() < n {
            let cur_idx = *order.last().unwrap();
            let cur = &draft_tracks[cur_idx];
            let cur_key = keys[cur_idx];
            let mut best_next = None;
            let mut best_cost = f64::INFINITY;

            for cand_idx in 0..n {
                if used[cand_idx] {
                    continue;
                }
                let cand = &draft_tracks[cand_idx];
                let bpm_cost = match (cur.bpm, cand.bpm) {
                    (Some(a), Some(b)) => {
                        let d = (b - a).abs();
                        // Slightly prefer gently rising energy (+0..+4 BPM) over drops
                        if b >= a { d } else { d * 1.15 }
                    }
                    _ => 7.0,
                };
                let key_cost = match (cur_key, keys[cand_idx]) {
                    (Some(ka), Some(kb)) => match camelot_compatibility(ka, kb) {
                        KeyMatchLevel::Exact => 0.0,
                        KeyMatchLevel::Adjacent => 2.5,
                        KeyMatchLevel::EnergyBoost => 5.0,
                        KeyMatchLevel::Clash => 14.0,
                    },
                    _ => 4.0,
                };
                let total_cost = bpm_cost + key_cost;
                if total_cost < best_cost {
                    best_cost = total_cost;
                    best_next = Some(cand_idx);
                }
            }
            if let Some(next_i) = best_next {
                used[next_i] = true;
                order.push(next_i);
            } else {
                break;
            }
        }

        let new_order: Vec<i64> = order.into_iter().map(|i| draft_tracks[i].id).collect();
        if new_order != self.draft_track_ids {
            self.draft_track_ids = new_order;
        }
    }

    pub fn reverse_order(&mut self) {
        if self.draft_track_ids.len() >= 2 {
            self.draft_track_ids.reverse();
        }
    }

    pub fn reset_for_library_switch(&mut self) {
        self.active_playlist_id = None;
        self.active_name = "New Set".to_string();
        self.name_edit_buf = "New Set".to_string();
        self.focus_name_requested = false;
        self.draft_track_ids.clear();
        self.auto_loaded = false;
        self.selection = MultiSelectState::default();
        self.focused_overview_playlist_id = None;
        self.pending_scroll_row = None;
        self.pending_autoplay_focus_id = None;
        self.dragging_reorder_idx = None;
        self.spring_hover_playlists_at = None;
        self.track_context_menu = None;
        self.overview_context_menu = None;
        self.save_as_open = false;
        self.new_playlist_input.clear();
        self.confirm_delete_id = None;
        self.export_modal_open = false;
        self.export_move_confirmed = false;
        self.status_banner = None;
        self.last_exported_dir = None;
    }
}

#[derive(Default)]
pub struct PlaylistPanelOutcome {
    pub reload_playlists: bool,
    pub config_changed: bool,
    pub locate_on_sonic_map: Option<i64>,
    pub edit_tags_track_ids: Vec<i64>,
    pub pending_undo_entries: Vec<UndoEntry>,
    pub trigger_undo: bool,
}

enum TrackListOp {
    MoveUp(usize),
    MoveDown(usize),
    Remove(Vec<i64>),
    Reorder { from_idx: usize, insert_before: usize },
}

enum PlaylistOverviewAction {
    SelectPlaylist(PlaylistSummary),
    OpenTracks(PlaylistSummary),
    OpenExport(PlaylistSummary),
    Delete(i64),
    Reorder {
        from_idx: usize,
        insert_before: usize,
    },
}

fn pointer_in_rect(ctx: &egui::Context, rect: egui::Rect) -> bool {
    ctx.input(|i| {
        i.pointer
            .interact_pos()
            .or_else(|| i.pointer.hover_pos())
            .is_some_and(|p| rect.contains(p))
    })
}

fn select_all_text_edit(ctx: &egui::Context, out: &mut egui::text_edit::TextEditOutput, buf: &str) {
    let char_len = buf.chars().count();
    out.state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(char_len),
        )));
    out.state.clone().store(ctx, out.response.id);
}

fn commit_active_name(
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    state: &mut PlaylistViewState,
    outcome: &mut PlaylistPanelOutcome,
) {
    let trimmed = state.name_edit_buf.trim().to_string();
    if trimmed.is_empty() {
        state.name_edit_buf = state.active_name.clone();
        return;
    }
    if let Some(pid) = state.active_playlist_id {
        if trimmed == state.active_name {
            state.name_edit_buf = trimmed;
            return;
        }
        let target = if playlists
            .iter()
            .any(|p| p.id != pid && p.name.eq_ignore_ascii_case(&trimmed))
        {
            unique_playlist_name_for_save(&trimmed, playlists)
        } else {
            trimmed
        };
        let prev_name = state.active_name.clone();
        let prev_color = playlists
            .iter()
            .find(|p| p.id == pid)
            .and_then(|p| p.color_hex.clone());
        match db.rename_playlist(pid, &target) {
            Ok(()) => {
                state.active_name = target.clone();
                state.name_edit_buf = target.clone();
                state.status_banner = Some(format!("Renamed set -> \"{target}\""));
                outcome.pending_undo_entries.push(UndoEntry::new(
                    format!("Rename playlist \"{prev_name}\" -> \"{target}\""),
                    vec![UndoOp::PlaylistMetaChange {
                        playlist_id: pid,
                        before_name: prev_name,
                        after_name: target,
                        before_color: prev_color.clone(),
                        after_color: prev_color,
                    }],
                ));
                outcome.reload_playlists = true;
            }
            Err(err) => {
                state.name_edit_buf = state.active_name.clone();
                state.status_banner = Some(format!("Rename failed: {err}"));
            }
        }
    } else {
        let name = unique_playlist_name_for_save(&trimmed, playlists);
        match db.create_playlist(&name, &state.draft_track_ids) {
            Ok(new_id) => {
                state.active_playlist_id = Some(new_id);
                state.active_name = name.clone();
                state.name_edit_buf = name.clone();
                state.auto_loaded = true;
                state.status_banner = Some(format!("Created set \"{name}\""));
                if let Ok(Some(snap)) = db.get_playlist_snapshot(new_id) {
                    outcome.pending_undo_entries.push(UndoEntry::new(
                        format!("Create playlist \"{name}\""),
                        vec![UndoOp::PlaylistLifecycle {
                            snapshot: snap,
                            existed_before: false,
                        }],
                    ));
                }
                outcome.reload_playlists = true;
            }
            Err(err) => {
                state.status_banner = Some(format!("Create failed: {err}"));
            }
        }
    }
}

fn persist_with_items_undo(
    state: &mut PlaylistViewState,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    outcome: &mut PlaylistPanelOutcome,
    label: impl Into<String>,
    before: Vec<i64>,
) {
    let was_uncreated = state.active_playlist_id.is_none();
    state.persist_active_playlist(db, playlists);
    if let Some(pid) = state.active_playlist_id {
        if was_uncreated {
            if let Ok(Some(snap)) = db.get_playlist_snapshot(pid) {
                outcome.pending_undo_entries.push(UndoEntry::new(
                    label,
                    vec![UndoOp::PlaylistLifecycle {
                        snapshot: snap,
                        existed_before: false,
                    }],
                ));
            }
        } else if before != state.draft_track_ids {
            outcome.pending_undo_entries.push(UndoEntry::new(
                label,
                vec![UndoOp::PlaylistItemsChange {
                    playlist_id: pid,
                    before_track_ids: before,
                    after_track_ids: state.draft_track_ids.clone(),
                }],
            ));
        }
    }
}

pub(crate) fn append_tracks_to_playlist_with_undo(
    db: &CatalogDb,
    playlist_id: i64,
    label: String,
    track_ids: &[i64],
) -> Result<((usize, usize), Option<UndoEntry>), String> {
    let before = db
        .get_playlist_snapshot(playlist_id)
        .map_err(|e| e.to_string())?
        .map(|s| s.track_ids)
        .unwrap_or_default();
    let res = db
        .append_tracks_to_playlist(playlist_id, track_ids)
        .map_err(|e| e.to_string())?;
    let entry = if res.0 > 0 {
        let after = db
            .get_playlist_snapshot(playlist_id)
            .map_err(|e| e.to_string())?
            .map(|s| s.track_ids)
            .unwrap_or_default();
        if before != after {
            Some(UndoEntry::new(
                label,
                vec![UndoOp::PlaylistItemsChange {
                    playlist_id,
                    before_track_ids: before,
                    after_track_ids: after,
                }],
            ))
        } else {
            None
        }
    } else {
        None
    };
    Ok((res, entry))
}

fn sync_playlist_playback_queue(draft_tracks: &[TrackRecord], audio: &mut AudioPlayer) {
    let q = draft_tracks
        .iter()
        .map(|t| PlaybackQueueItem::new(t.id, PathBuf::from(&t.file_path), t.duration_secs))
        .collect();
    audio.set_playback_queue(PlaybackSource::Playlist, q);
}

fn delete_playlist_tracks_with_autoplay(
    targets: &[i64],
    visible_ids: &[i64],
    draft_tracks: &[TrackRecord],
    state: &mut PlaylistViewState,
    config: &AppConfig,
    audio: &mut AudioPlayer,
) {
    if targets.is_empty() {
        return;
    }
    if config.auto_play_next_on_delete {
        if let Some(next_idx) = next_track_index_after_delete(visible_ids, targets) {
            if let Some(next_track) = draft_tracks.get(next_idx) {
                state
                    .selection
                    .handle_row_click(visible_ids, next_track.id, false, false);
                state.pending_scroll_row = Some(next_idx);
                audio.play_track(
                    next_track.id,
                    Path::new(&next_track.file_path),
                    next_track.duration_secs,
                    config.needle_drop_preview,
                );
            }
        }
    }
    if audio
        .current_track_id()
        .is_some_and(|cid| targets.contains(&cid))
        && !config.auto_play_next_on_delete
    {
        audio.stop();
    }
    state.remove_track_ids(targets);
}

#[allow(clippy::too_many_arguments)]
pub fn render_playlist_panel(
    ui: &mut Ui,
    config: &mut AppConfig,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    draft_tracks: &[TrackRecord],
    is_exporting: bool,
    last_undo_label: Option<&str>,
    state: &mut PlaylistViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> PlaylistPanelOutcome {
    let mut outcome = PlaylistPanelOutcome::default();
    let panel_has_focus = is_set_builder_focused(ui.ctx());
    let drag_payload_preview = egui::DragAndDrop::payload::<TrackDragPayload>(ui.ctx());

    // Clear internal reorder drag when pointer is no longer held
    if state.dragging_reorder_idx.is_some()
        && drag_payload_preview.is_none()
        && !ui.ctx().input(|i| i.pointer.primary_down())
    {
        state.dragging_reorder_idx = None;
    }

    let visible_ids: Vec<i64> = draft_tracks.iter().map(|t| t.id).collect();
    state.selection.retain_visible(&visible_ids);

    if let Some(autoplay_id) = state.pending_autoplay_focus_id.take() {
        if let Some(idx) = visible_ids.iter().position(|&id| id == autoplay_id) {
            state
                .selection
                .handle_row_click(&visible_ids, autoplay_id, false, false);
            state.pending_scroll_row = Some(idx);
        }
    }

    let active_color = state
        .active_playlist_id
        .and_then(|pid| playlists.iter().find(|p| p.id == pid))
        .map(playlist_display_color)
        .unwrap_or_else(accent_cyan);

    ui.add_space(4.0);
    // Header row with vector Headphones icon, Tracks | Playlists view switch, Focus cue, and Close icon
    ui.horizontal(|ui| {
        let (icon_rect, _) =
            ui.allocate_exact_size(egui::vec2(18.0, 20.0), egui::Sense::hover());
        paint_ui_icon(
            ui.painter(),
            UiIcon::Headphones,
            icon_rect.center(),
            1.05,
            active_color,
        );
        if styled_tab_button(
            ui,
            !config.set_builder_show_playlists,
            "Tracks",
            text_primary(),
        )
        .on_hover_text(
            "View tracks inside the selected set (drop tracks here to add • Mouse Back/Forward toggles Tracks <-> Playlists)",
        )
        .clicked()
            && config.set_builder_show_playlists
        {
            config.set_builder_show_playlists = false;
            outcome.config_changed = true;
        }
        let pl_lbl = format!("Playlists ({})", playlists.len());
        let pl_tab_resp = styled_tab_button(
            ui,
            config.set_builder_show_playlists,
            &pl_lbl,
            text_primary(),
        )
        .on_hover_text(
            "View all playlists (drag tracks onto any playlist, hover while dragging, or use Mouse Back/Forward buttons)",
        );

        // Spring-loaded Playlists tab when dragging a track from Tracks view or main tabs
        if let Some(ref payload) = drag_payload_preview {
            if !config.set_builder_show_playlists
                && pointer_in_rect(ui.ctx(), pl_tab_resp.rect.expand(4.0))
            {
                ui.painter().rect_stroke(
                    pl_tab_resp.rect,
                    Rounding::same(7.0),
                    Stroke::new(2.0_f32, accent_emerald()),
                );
                let now = Instant::now();
                match state.spring_hover_playlists_at {
                    Some(started) if now.duration_since(started).as_millis() >= 250 => {
                        config.set_builder_show_playlists = true;
                        outcome.config_changed = true;
                        state.spring_hover_playlists_at = None;
                    }
                    None => {
                        state.spring_hover_playlists_at = Some(now);
                        ui.ctx().request_repaint();
                    }
                    _ => {
                        ui.ctx().request_repaint();
                    }
                }
                if payload.from_playlist_id.is_some()
                    && ui.ctx().input(|i| i.pointer.any_released())
                {
                    config.set_builder_show_playlists = true;
                    outcome.config_changed = true;
                }
            } else if !pointer_in_rect(ui.ctx(), pl_tab_resp.rect.expand(4.0)) {
                state.spring_hover_playlists_at = None;
            }
        } else {
            state.spring_hover_playlists_at = None;
        }

        if pl_tab_resp.clicked() && !config.set_builder_show_playlists {
            config.set_builder_show_playlists = true;
            outcome.config_changed = true;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui_icon_button(ui, UiIcon::Close, egui::vec2(24.0, 22.0), text_muted())
                .on_hover_text("Close Set Builder panel")
                .clicked()
            {
                config.playlist_panel_open = false;
                set_set_builder_focused(ui.ctx(), false);
                outcome.config_changed = true;
            }
            if panel_has_focus {
                ui.label(
                    RichText::new("Focus")
                        .size(10.5)
                        .strong()
                        .color(accent_cyan()),
                )
                .on_hover_text(
                    "Set Builder has Up/Down/Enter/Space/Delete keyboard focus (press Tab to switch panels)",
                );
            }
        });
    });

    ui.add_space(4.0);

    let modal_open = state.save_as_open
        || state.confirm_delete_id.is_some()
        || state.export_modal_open
        || state.track_context_menu.is_some()
        || state.overview_context_menu.is_some();

    if !modal_open {
        let (mouse_back, mouse_forward) = ui.ctx().input(|i| {
            (
                i.pointer.button_clicked(egui::PointerButton::Extra1),
                i.pointer.button_clicked(egui::PointerButton::Extra2),
            )
        });
        if mouse_back || mouse_forward {
            config.set_builder_show_playlists = !config.set_builder_show_playlists;
            outcome.config_changed = true;
        }
    }

    if config.set_builder_show_playlists {
        render_playlists_overview(
            ui,
            config,
            db,
            playlists,
            draft_tracks,
            is_exporting,
            last_undo_label,
            panel_has_focus,
            state,
            audio,
            engine,
            &mut outcome,
        );
        return outcome;
    }

    // Panel-focused DJ Keyboard Shortcuts inside Set Builder Tracks view
    let modal_open = state.save_as_open
        || state.confirm_delete_id.is_some()
        || state.export_modal_open
        || state.track_context_menu.is_some()
        || state.overview_context_menu.is_some();
    if panel_has_focus && !ui.ctx().wants_keyboard_input() && !modal_open {
        let (shift, ctrl, alt) = ui.input(|i| {
            (
                i.modifiers.shift,
                i.modifiers.ctrl || i.modifiers.command,
                i.modifiers.alt,
            )
        });
        let plain = !ctrl && !alt;

        if alt && ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            if let Some(fid) = state.selection.focused_id() {
                if let Some(idx) = visible_ids.iter().position(|&id| id == fid) {
                    if idx > 0 {
                        let before = state.draft_track_ids.clone();
                        state.move_item_up(idx);
                        persist_with_items_undo(
                            state,
                            db,
                            playlists,
                            &mut outcome,
                            format!("Move track up in \"{}\"", state.active_name),
                            before,
                        );
                        state.pending_scroll_row = Some(idx - 1);
                        outcome.reload_playlists = true;
                    }
                }
            }
        } else if alt && ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            if let Some(fid) = state.selection.focused_id() {
                if let Some(idx) = visible_ids.iter().position(|&id| id == fid) {
                    if idx + 1 < visible_ids.len() {
                        let before = state.draft_track_ids.clone();
                        state.move_item_down(idx);
                        persist_with_items_undo(
                            state,
                            db,
                            playlists,
                            &mut outcome,
                            format!("Move track down in \"{}\"", state.active_name),
                            before,
                        );
                        state.pending_scroll_row = Some(idx + 1);
                        outcome.reload_playlists = true;
                    }
                }
            }
        } else {
            let nav_step: Option<(usize, i64)> = if ui.input(|i| {
                i.key_pressed(egui::Key::ArrowDown) || (plain && i.key_pressed(egui::Key::S))
            }) {
                state.selection.step_focus(&visible_ids, 1, shift)
            } else if ui.input(|i| {
                i.key_pressed(egui::Key::ArrowUp) || (plain && i.key_pressed(egui::Key::W))
            }) {
                state.selection.step_focus(&visible_ids, -1, shift)
            } else if ui.input(|i| i.key_pressed(egui::Key::PageDown)) {
                state.selection.step_focus(&visible_ids, 10, shift)
            } else if ui.input(|i| i.key_pressed(egui::Key::PageUp)) {
                state.selection.step_focus(&visible_ids, -10, shift)
            } else if ui.input(|i| i.key_pressed(egui::Key::Home)) {
                state.selection.jump_focus(&visible_ids, false, shift)
            } else if ui.input(|i| i.key_pressed(egui::Key::End)) {
                state.selection.jump_focus(&visible_ids, true, shift)
            } else {
                None
            };

            if let Some((idx, tid)) = nav_step {
                state.pending_scroll_row = Some(idx);
                if config.auto_play_on_nav && !shift {
                    if let Some(t) = draft_tracks.get(idx) {
                        sync_playlist_playback_queue(draft_tracks, audio);
                        audio.play_track(
                            tid,
                            Path::new(&t.file_path),
                            t.duration_secs,
                            config.needle_drop_preview,
                        );
                    }
                }
            }
        }

        if ui.input(|i| i.key_pressed(egui::Key::Space)) {
            let target_id = state
                .selection
                .focused_id()
                .or_else(|| visible_ids.first().copied());
            if let Some(tid) = target_id {
                if audio.current_track_id() == Some(tid) {
                    audio.toggle_pause();
                } else if let Some((idx, t)) =
                    draft_tracks.iter().enumerate().find(|(_, tr)| tr.id == tid)
                {
                    if state.selection.focused_id().is_none() {
                        state
                            .selection
                            .handle_row_click(&visible_ids, tid, false, false);
                    }
                    state.pending_scroll_row = Some(idx);
                    sync_playlist_playback_queue(draft_tracks, audio);
                    audio.play_track(
                        tid,
                        Path::new(&t.file_path),
                        t.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let delta = if shift { -1 } else { 1 };
            if let Some((idx, tid)) = state.selection.step_focus(&visible_ids, delta, false) {
                state.pending_scroll_row = Some(idx);
                if let Some(t) = draft_tracks.get(idx) {
                    sync_playlist_playback_queue(draft_tracks, audio);
                    audio.play_track(
                        tid,
                        Path::new(&t.file_path),
                        t.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        let big_jump = if shift { 30.0 } else { 10.0 };
        if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowRight) || (plain && i.key_pressed(egui::Key::D))
        }) {
            audio.seek_relative(big_jump);
        }
        if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowLeft) || (plain && i.key_pressed(egui::Key::A))
        }) {
            audio.seek_relative(-big_jump);
        }
        if let Some(frac) = shift_digit_seek_fraction(ui) {
            audio.seek_fraction(frac);
        }
        if plain && ui.input(|i| i.key_pressed(egui::Key::M)) {
            audio.toggle_mute();
        }
        if ctrl && ui.input(|i| i.key_pressed(egui::Key::A)) {
            state.selection.select_all_checked(&visible_ids);
        }
        if plain && ui.input(|i| i.key_pressed(egui::Key::X)) {
            state.selection.toggle_highlighted_checked();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
            let targets = selected_playlist_track_ids(&visible_ids, &state.selection);
            if !targets.is_empty() {
                let before = state.draft_track_ids.clone();
                delete_playlist_tracks_with_autoplay(
                    &targets,
                    &visible_ids,
                    draft_tracks,
                    state,
                    config,
                    audio,
                );
                let removed_n = targets.len();
                persist_with_items_undo(
                    state,
                    db,
                    playlists,
                    &mut outcome,
                    format!("Remove {removed_n} track(s) from \"{}\"", state.active_name),
                    before,
                );
                state.status_banner = Some(format!(
                    "Removed {removed_n} track(s) from \"{}\" (Ctrl+Z to Undo)",
                    state.active_name
                ));
                outcome.reload_playlists = true;
            }
        }
    }

    // Active Playlist Bar (auto-saved on every edit, inline click-to-overwrite Name + Enter)
    full_width_card(ui, |ui| {
        ui.horizontal(|ui| {
            let (dot_r, _) =
                ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot_r.center(), 4.5, active_color);
            ui.label(RichText::new("Set:").size(12.0).color(text_muted()));
            let selected_text = if let Some(pid) = state.active_playlist_id {
                playlists
                    .iter()
                    .find(|p| p.id == pid)
                    .map(|p| {
                        format!(
                            "{} ({} • {})",
                            p.name,
                            p.track_count,
                            format_duration_compact(p.total_duration_secs)
                        )
                    })
                    .unwrap_or_else(|| state.active_name.clone())
            } else {
                format!("(New: {})", state.active_name)
            };

            egui::ComboBox::from_id_salt("playlist_selector_combo")
                .width((ui.available_width() - 10.0).max(120.0))
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    for p in playlists {
                        let col = playlist_display_color(p);
                        let label = format!(
                            "{} ({} • {})",
                            p.name,
                            p.track_count,
                            format_duration_compact(p.total_duration_secs)
                        );
                        if ui
                            .selectable_label(
                                state.active_playlist_id == Some(p.id),
                                RichText::new(label).color(col),
                            )
                            .clicked()
                            && state.load_playlist(db, p)
                        {
                            state.status_banner = Some(format!(
                                "Loaded \"{}\" ({} track(s))",
                                p.name,
                                state.draft_track_ids.len()
                            ));
                            outcome.reload_playlists = true;
                        }
                    }
                });
        });

        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Name:").size(12.0).color(text_muted()));
            let name_id = egui::Id::new("set_builder_inline_name");
            let mut out = egui::TextEdit::singleline(&mut state.name_edit_buf)
                .id(name_id)
                .hint_text("Type set name & press Enter…")
                .desired_width((ui.available_width() - 12.0).max(80.0))
                .show(ui);

            if state.focus_name_requested {
                out.response.request_focus();
                select_all_text_edit(ui.ctx(), &mut out, &state.name_edit_buf);
                state.focus_name_requested = false;
            } else if out.response.gained_focus() {
                select_all_text_edit(ui.ctx(), &mut out, &state.name_edit_buf);
            }

            let esc_pressed = out.response.has_focus()
                && ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
            let enter_pressed = (out.response.has_focus() || out.response.lost_focus())
                && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter));

            if esc_pressed {
                state.name_edit_buf = state.active_name.clone();
                out.response.surrender_focus();
            } else if enter_pressed {
                commit_active_name(db, playlists, state, &mut outcome);
                out.response.surrender_focus();
            } else if out.response.lost_focus() {
                if state.name_edit_buf.trim() != state.active_name.trim()
                    && !state.name_edit_buf.trim().is_empty()
                {
                    commit_active_name(db, playlists, state, &mut outcome);
                } else {
                    state.name_edit_buf = state.active_name.clone();
                }
            } else if !out.response.has_focus() && state.name_edit_buf != state.active_name {
                state.name_edit_buf = state.active_name.clone();
            }
        });

        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
            if ui
                .add(
                    egui::Button::new("+ New")
                        .small()
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text("Create a fresh empty set (type name & press Enter)")
                .clicked()
            {
                let next_name = next_available_set_name(playlists);
                state.active_playlist_id = None;
                state.active_name = next_name.clone();
                state.name_edit_buf = next_name;
                state.draft_track_ids.clear();
                state.auto_loaded = true;
                state.focus_name_requested = true;
                state.status_banner = Some("Type a name above and press Enter".to_string());
                outcome.reload_playlists = true;
            }

            if ui
                .add(
                    egui::Button::new("Duplicate…")
                        .small()
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text("Save a copy under a new playlist name")
                .clicked()
            {
                state.save_as_input = next_copy_name(&state.active_name, playlists);
                state.save_as_open = true;
            }

            if let Some(pid) = state.active_playlist_id {
                if ui_icon_button(ui, UiIcon::Trash, egui::vec2(24.0, 21.0), accent_red())
                    .on_hover_text("Delete this playlist")
                    .clicked()
                {
                    state.confirm_delete_id = Some(pid);
                }
            }
        });
    });

    ui.add_space(4.0);

    // Working-DJ Set Telemetry & Prep Controls
    let total_duration: f64 = draft_tracks.iter().filter_map(|t| t.duration_secs).sum();
    let total_bytes: u64 = draft_tracks.iter().map(|t| t.file_size).sum();
    let mut min_bpm: Option<f64> = None;
    let mut max_bpm: Option<f64> = None;
    for t in draft_tracks {
        if let Some(bpm) = t.bpm {
            min_bpm = Some(min_bpm.map_or(bpm, |m| m.min(bpm)));
            max_bpm = Some(max_bpm.map_or(bpm, |m| m.max(bpm)));
        }
    }

    full_width_card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} track(s) • {} • {}",
                    draft_tracks.len(),
                    format_duration_compact(total_duration),
                    format_bytes(total_bytes)
                ))
                .strong()
                .size(12.0)
                .color(active_color),
            );
            if let (Some(lo), Some(hi)) = (min_bpm, max_bpm) {
                let bpm_text = if (hi - lo).abs() < 0.05 {
                    format!("{:.0} BPM", lo)
                } else {
                    format!("{:.0}-{:.0} BPM", lo, hi)
                };
                status_pill(ui, &bpm_text, accent_emerald());
            }
        });

        ui.add_space(4.0);
        let can_sort = draft_tracks.len() >= 2;
        let can_clear = !draft_tracks.is_empty();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
            if ui
                .add_enabled(
                    can_sort,
                    egui::Button::new("BPM")
                        .small()
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text("Sort set tracks from lowest to highest BPM")
                .clicked()
            {
                let before = state.draft_track_ids.clone();
                state.sort_by_bpm(draft_tracks);
                persist_with_items_undo(
                    state,
                    db,
                    playlists,
                    &mut outcome,
                    format!("Sort \"{}\" by BPM", state.active_name),
                    before,
                );
                outcome.reload_playlists = true;
            }
            if ui
                .add_enabled(
                    can_sort,
                    egui::Button::new("Key")
                        .small()
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text("Sort set tracks along the Camelot Wheel (1A..12B)")
                .clicked()
            {
                let before = state.draft_track_ids.clone();
                state.sort_by_camelot_key(draft_tracks);
                persist_with_items_undo(
                    state,
                    db,
                    playlists,
                    &mut outcome,
                    format!("Sort \"{}\" by Key", state.active_name),
                    before,
                );
                outcome.reload_playlists = true;
            }
            if ui
                .add_enabled(
                    can_sort,
                    egui::Button::new("Smart Flow")
                        .small()
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text(
                    "Auto-order tracks to minimize BPM jumps and harmonic key clashes",
                )
                .clicked()
            {
                let before = state.draft_track_ids.clone();
                state.sort_by_smart_dj_flow(draft_tracks);
                persist_with_items_undo(
                    state,
                    db,
                    playlists,
                    &mut outcome,
                    format!("Sort \"{}\" by Smart Flow", state.active_name),
                    before,
                );
                outcome.reload_playlists = true;
            }
            if ui
                .add_enabled(
                    can_sort,
                    egui::Button::new("Reverse")
                        .small()
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text("Reverse track order")
                .clicked()
            {
                let before = state.draft_track_ids.clone();
                state.reverse_order();
                persist_with_items_undo(
                    state,
                    db,
                    playlists,
                    &mut outcome,
                    format!("Reverse order of \"{}\"", state.active_name),
                    before,
                );
                outcome.reload_playlists = true;
            }
            if ui
                .add_enabled(
                    can_clear,
                    egui::Button::new(RichText::new("Clear").color(accent_amber()))
                        .small()
                        .wrap_mode(egui::TextWrapMode::Extend),
                )
                .on_hover_text("Remove all tracks from this set (Ctrl+Z to Undo)")
                .clicked()
            {
                let before = state.draft_track_ids.clone();
                let cleared_count = before.len();
                state.clear_items();
                persist_with_items_undo(
                    state,
                    db,
                    playlists,
                    &mut outcome,
                    format!("Clear {cleared_count} track(s) from \"{}\"", state.active_name),
                    before,
                );
                state.status_banner = Some(format!(
                    "Cleared {cleared_count} track(s) from \"{}\" (Ctrl+Z to Undo)",
                    state.active_name
                ));
                outcome.reload_playlists = true;
            }
        });

        ui.add_space(3.0);
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut config.continuous_autoplay, "Auto-Next")
                .on_hover_text(
                    "Automatically play the next track in your set from 0:00 when the current track finishes",
                )
                .changed()
            {
                outcome.config_changed = true;
            }
        });
    });

    ui.add_space(4.0);

    // Export & feedback footer pinned cleanly at the bottom before sizing the track list
    render_export_footer(
        ui,
        is_exporting,
        !draft_tracks.is_empty(),
        false,
        playlists,
        last_undo_label,
        state,
        &mut outcome,
    );

    // Track list area fills the remaining height cleanly & acts as reorder + drag-drop target
    let list_height = (ui.available_height() - 28.0).max(90.0);

    let mut pending_op: Option<TrackListOp> = None;
    let prev_playing_id = audio.current_track_id();
    let is_reorder_dragging = state.dragging_reorder_idx.is_some();
    let external_drag = !is_reorder_dragging && drag_payload_preview.is_some();
    let mut hovered_insert_slot: Option<usize> = None;
    let (shift_down, ctrl_down) =
        ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));

    let list_card_resp = full_width_card(ui, |ui| {
        if let Some(ref payload) = drag_payload_preview {
            let hint_txt = if is_reorder_dragging {
                format!(
                    "Drop between tracks to reorder (or hold over Playlists tab to move \"{}\")",
                    payload.label
                )
            } else {
                format!("+ Drop {} into \"{}\"", payload.label, state.active_name)
            };
            ui.label(
                RichText::new(hint_txt)
                    .size(11.5)
                    .strong()
                    .color(if is_reorder_dragging {
                        accent_cyan()
                    } else {
                        accent_emerald()
                    }),
            );
            ui.add_space(2.0);
        }
        if draft_tracks.is_empty() {
            ui.set_min_height(list_height);
            ui.vertical_centered(|ui| {
                ui.add_space(24.0);
                ui.label(
                    RichText::new("Your set is empty.")
                        .strong()
                        .color(text_primary()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Drag tracks here from Library, Sound Map, Re-genre, or AI Detector - or press P.",
                    )
                    .size(11.5)
                    .color(text_muted()),
                );
            });
        } else {
            ScrollArea::vertical()
                .id_salt("playlist_draft_tracks_scroll")
                .max_height(list_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let row_font = list_text_size();
                    let sub_font = list_text_secondary_size();
                    let count = draft_tracks.len();
                    let pad_width = if count >= 100 { 3 } else { 2 };
                    let mut prev_bpm: Option<f64> = None;
                    let mut prev_key: Option<CamelotKey> = None;
                    let scroll_row_w = (ui.available_width() - 12.0).max(160.0);
                    let row_inner_w = (scroll_row_w - 12.0).max(136.0);
                    let scroll_row = state.pending_scroll_row.take();
                    let pointer_pos = ui.ctx().input(|i| {
                        i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                    });

                    for (idx, t) in draft_tracks.iter().enumerate() {
                        let curr_key = t.musical_key.as_deref().and_then(parse_camelot_key);
                        // Consecutive DJ transition cue (BPM jump > 8 BPM or Key Clash)
                        let bpm_jump = match (prev_bpm, t.bpm) {
                            (Some(pb), Some(cb)) if (cb - pb).abs() > 8.0 => Some(cb - pb),
                            _ => None,
                        };
                        let key_clash = match (prev_key, curr_key) {
                            (Some(pk), Some(ck))
                                if camelot_compatibility(pk, ck) == KeyMatchLevel::Clash =>
                            {
                                Some((format_camelot(pk), format_camelot(ck)))
                            }
                            _ => None,
                        };
                        if bpm_jump.is_some() || key_clash.is_some() {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if let Some(delta) = bpm_jump {
                                    let sign = if delta > 0.0 { "+" } else { "" };
                                    ui.label(
                                        RichText::new(format!("  BPM {sign}{delta:.0}"))
                                            .size(sub_font)
                                            .color(accent_amber()),
                                    );
                                }
                                if let Some((pk, ck)) = key_clash {
                                    ui.label(
                                        RichText::new(format!("  Key {pk}->{ck}"))
                                            .size(sub_font)
                                            .color(accent_amber()),
                                    );
                                }
                            });
                        }
                        prev_bpm = t.bpm;
                        prev_key = curr_key;

                        let is_playing = audio.current_track_id() == Some(t.id);
                        let is_highlighted = state.selection.is_highlighted(t.id);
                        let is_drag_source = state.dragging_reorder_idx == Some(idx);
                        let row_fill = if is_playing {
                            tint_surface(accent_emerald(), 0.20)
                        } else if is_drag_source {
                            tint_surface(accent_cyan(), 0.22)
                        } else if is_highlighted {
                            palette().selection_bg
                        } else if idx % 2 == 1 {
                            bg_elevated()
                        } else {
                            Color32::TRANSPARENT
                        };

                        let row_frame = egui::Frame::none()
                            .fill(row_fill)
                            .rounding(Rounding::same(4.0))
                            .inner_margin(egui::Margin::symmetric(6.0, 4.0))
                            .show(ui, |ui| {
                                ui.set_width(row_inner_w);
                                let actions_w = 70.0_f32;
                                let ((play_resp, title_str), ()) = render_split_top_row(
                                    ui,
                                    actions_w,
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{:0width$}",
                                                idx + 1,
                                                width = pad_width
                                            ))
                                            .monospace()
                                            .size(sub_font)
                                            .color(active_color),
                                        );

                                        let title_str = track_short_label(t);
                                        let title_rt = if is_playing {
                                            RichText::new(&title_str)
                                                .strong()
                                                .size(row_font)
                                                .color(accent_emerald())
                                        } else {
                                            RichText::new(&title_str)
                                                .size(row_font)
                                                .color(text_primary())
                                        };
                                        let title_w = (ui.available_width() - 2.0).max(40.0);
                                        let lbl_resp = ui
                                            .allocate_ui(Vec2::new(title_w, 19.0), |ui| {
                                                ui.set_max_width(title_w);
                                                ui.add(
                                                    egui::Label::new(title_rt)
                                                        .wrap()
                                                        .sense(egui::Sense::click_and_drag()),
                                                )
                                            })
                                            .inner;
                                        (lbl_resp, title_str)
                                    },
                                    |ui| {
                                        if ui_icon_button(
                                            ui,
                                            UiIcon::Trash,
                                            Vec2::new(20.0, 19.0),
                                            text_muted(),
                                        )
                                        .on_hover_text("Remove from set")
                                        .clicked()
                                        {
                                            pending_op = Some(TrackListOp::Remove(vec![t.id]));
                                        }
                                        ui.add_enabled_ui(idx + 1 < count, |ui| {
                                            if ui_icon_button(
                                                ui,
                                                UiIcon::ArrowDown,
                                                Vec2::new(20.0, 19.0),
                                                text_muted(),
                                            )
                                            .on_hover_text("Move down")
                                            .clicked()
                                            {
                                                pending_op = Some(TrackListOp::MoveDown(idx));
                                            }
                                        });
                                        ui.add_enabled_ui(idx > 0, |ui| {
                                            if ui_icon_button(
                                                ui,
                                                UiIcon::ArrowUp,
                                                Vec2::new(20.0, 19.0),
                                                text_muted(),
                                            )
                                            .on_hover_text("Move up")
                                            .clicked()
                                            {
                                                pending_op = Some(TrackListOp::MoveUp(idx));
                                            }
                                        });
                                    },
                                );
                                let play_resp = play_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(format!(
                                        "Click to {} • Drag up/down to reorder (or drop on Playlists tab) • Right-click for Copy/Move • {}\nGenre: {}",
                                        if is_playing { "stop" } else { "play preview" },
                                        t.file_path,
                                        t.genre
                                    ));

                                if play_resp.drag_started() {
                                    state.dragging_reorder_idx = Some(idx);
                                    let drag_ids = selected_playlist_drag_ids(
                                        &visible_ids,
                                        &state.selection,
                                        t.id,
                                    );
                                    start_track_drag_with_source(
                                        ui.ctx(),
                                        drag_ids,
                                        &title_str,
                                        state.active_playlist_id,
                                    );
                                }
                                if play_resp.clicked() {
                                    set_set_builder_focused(ui.ctx(), true);
                                    if shift_down || ctrl_down {
                                        state.selection.handle_row_click(
                                            &visible_ids,
                                            t.id,
                                            shift_down,
                                            ctrl_down,
                                        );
                                    } else {
                                        state.selection.handle_row_click(
                                            &visible_ids,
                                            t.id,
                                            false,
                                            false,
                                        );
                                        if is_playing {
                                            audio.stop();
                                        } else {
                                            sync_playlist_playback_queue(draft_tracks, audio);
                                            audio.play_track(
                                                t.id,
                                                Path::new(&t.file_path),
                                                t.duration_secs,
                                                config.needle_drop_preview,
                                            );
                                        }
                                    }
                                }
                                if play_resp.secondary_clicked() {
                                    set_set_builder_focused(ui.ctx(), true);
                                    let targets = selected_playlist_drag_ids(
                                        &visible_ids,
                                        &state.selection,
                                        t.id,
                                    );
                                    let pos = play_resp
                                        .interact_pointer_pos()
                                        .unwrap_or(play_resp.rect.left_bottom());
                                    state.track_context_menu = Some(PlaylistTrackContextMenu {
                                        pos,
                                        target_ids: targets,
                                        primary_idx: idx,
                                        primary_track_id: t.id,
                                        primary_label: title_str.clone(),
                                        primary_path: t.file_path.clone(),
                                        primary_duration: t.duration_secs,
                                        copy_submenu_open: false,
                                        move_submenu_open: false,
                                        just_opened: true,
                                    });
                                }

                                // Secondary compact info line: Genre • BPM • Key • Duration
                                ui.horizontal(|ui| {
                                    ui.add_space(22.0);
                                    let gcol = genre_color(&t.genre);
                                    ui.label(
                                        RichText::new(&t.genre)
                                            .size(sub_font)
                                            .strong()
                                            .color(gcol),
                                    );
                                    if let Some(bpm) = t.bpm {
                                        let bpm_str = if (bpm - bpm.round()).abs() < 0.05 {
                                            format!("{:.0} BPM", bpm.round())
                                        } else {
                                            format!("{bpm:.1} BPM")
                                        };
                                        ui.label(
                                            RichText::new(bpm_str)
                                                .monospace()
                                                .size(sub_font)
                                                .color(text_muted()),
                                        );
                                    }
                                    if let Some(key) =
                                        t.musical_key.as_deref().map(str::trim).filter(|k| !k.is_empty())
                                    {
                                        ui.label(
                                            RichText::new(key)
                                                .monospace()
                                                .size(sub_font)
                                                .color(text_muted()),
                                        );
                                    }
                                    if let Some(dur) = t.duration_secs {
                                        ui.label(
                                            RichText::new(format_duration_compact(dur))
                                                .monospace()
                                                .size(sub_font)
                                                .color(text_muted()),
                                        );
                                    }
                                });
                            });

                        if scroll_row == Some(idx) {
                            row_frame.response.scroll_to_me(Some(egui::Align::Center));
                        }

                        // Compute drop insertion slot while dragging
                        if drag_payload_preview.is_some() {
                            let rr = row_frame.response.rect;
                            if let Some(mpos) = pointer_pos {
                                if rr.expand2(egui::vec2(6.0, 3.0)).contains(mpos) {
                                    let insert_after = mpos.y >= rr.center().y;
                                    let target_slot = if insert_after { idx + 1 } else { idx };
                                    hovered_insert_slot = Some(target_slot);
                                    let line_y = if insert_after { rr.bottom() } else { rr.top() };
                                    let line_col = if is_reorder_dragging {
                                        accent_cyan()
                                    } else {
                                        accent_emerald()
                                    };
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(rr.left() + 4.0, line_y),
                                            egui::pos2(rr.right() - 4.0, line_y),
                                        ],
                                        Stroke::new(2.5_f32, line_col),
                                    );
                                    ui.painter().circle_filled(
                                        egui::pos2(rr.left() + 6.0, line_y),
                                        3.5,
                                        line_col,
                                    );
                                }
                            }
                        }
                    }
                });
        }
    });

    // Drop target handling (internal reorder OR external drop from Library / Map / Re-genre / AI)
    if drag_payload_preview.is_some() && pointer_in_rect(ui.ctx(), list_card_resp.response.rect) {
        if external_drag {
            ui.painter().rect_stroke(
                list_card_resp.response.rect,
                Rounding::same(10.0),
                Stroke::new(2.0_f32, accent_emerald()),
            );
        }
        if ui.ctx().input(|i| i.pointer.any_released()) {
            if let Some(src_idx) = state.dragging_reorder_idx.take() {
                let _ = egui::DragAndDrop::take_payload::<TrackDragPayload>(ui.ctx());
                if let Some(slot) = hovered_insert_slot {
                    pending_op = Some(TrackListOp::Reorder {
                        from_idx: src_idx,
                        insert_before: slot,
                    });
                }
            } else if let Some(dropped) =
                egui::DragAndDrop::take_payload::<TrackDragPayload>(ui.ctx())
            {
                let before = state.draft_track_ids.clone();
                let was_uncreated = state.active_playlist_id.is_none();
                let (added, skipped) = if let Some(slot) = hovered_insert_slot {
                    state.insert_tracks_at_and_persist(db, playlists, &dropped.track_ids, slot)
                } else {
                    state.add_tracks_and_persist(db, playlists, &dropped.track_ids)
                };
                if added > 0 {
                    if let Some(pid) = state.active_playlist_id {
                        if was_uncreated {
                            if let Ok(Some(snap)) = db.get_playlist_snapshot(pid) {
                                outcome.pending_undo_entries.push(UndoEntry::new(
                                    format!("Create playlist \"{}\" ({added} track(s))", state.active_name),
                                    vec![UndoOp::PlaylistLifecycle {
                                        snapshot: snap,
                                        existed_before: false,
                                    }],
                                ));
                            }
                        } else if before != state.draft_track_ids {
                            outcome.pending_undo_entries.push(UndoEntry::new(
                                format!("Add {added} track(s) -> \"{}\"", state.active_name),
                                vec![UndoOp::PlaylistItemsChange {
                                    playlist_id: pid,
                                    before_track_ids: before,
                                    after_track_ids: state.draft_track_ids.clone(),
                                }],
                            ));
                        }
                    }
                }
                let msg = match (added, skipped) {
                    (0, _) => format!("Track(s) already in \"{}\"", state.active_name),
                    (a, 0) => format!("Added {a} track(s) -> \"{}\"", state.active_name),
                    (a, s) => format!(
                        "Added {a} track(s) -> \"{}\" ({s} already in set)",
                        state.active_name
                    ),
                };
                state.status_banner = Some(msg);
                outcome.reload_playlists = true;
            }
        }
    } else if ui.ctx().input(|i| i.pointer.any_released()) && state.dragging_reorder_idx.is_some()
    {
        state.dragging_reorder_idx = None;
    }

    if let Some(op) = pending_op {
        let before = state.draft_track_ids.clone();
        let undo_label = match op {
            TrackListOp::MoveUp(i) => {
                state.move_item_up(i);
                format!("Move track up in \"{}\"", state.active_name)
            }
            TrackListOp::MoveDown(i) => {
                state.move_item_down(i);
                format!("Move track down in \"{}\"", state.active_name)
            }
            TrackListOp::Remove(ref ids) => {
                delete_playlist_tracks_with_autoplay(
                    ids,
                    &visible_ids,
                    draft_tracks,
                    state,
                    config,
                    audio,
                );
                format!(
                    "Remove {} track(s) from \"{}\"",
                    ids.len(),
                    state.active_name
                )
            }
            TrackListOp::Reorder {
                from_idx,
                insert_before,
            } => {
                let _ = state.move_item_to(from_idx, insert_before);
                format!("Reorder track in \"{}\"", state.active_name)
            }
        };
        persist_with_items_undo(
            state,
            db,
            playlists,
            &mut outcome,
            undo_label,
            before,
        );
        outcome.reload_playlists = true;
    }

    render_track_context_menu(
        ui.ctx(),
        config,
        db,
        playlists,
        draft_tracks,
        &visible_ids,
        state,
        audio,
        &mut outcome,
    );
    render_save_as_modal(ui.ctx(), db, playlists, state, &mut outcome);
    render_delete_modal(ui.ctx(), db, playlists, state, &mut outcome);
    render_export_modal(
        ui.ctx(),
        config,
        db,
        playlists,
        draft_tracks,
        is_exporting,
        state,
        audio,
        engine,
        &mut outcome,
    );

    let now_playing = audio.current_track_id();
    if let Some(cid) = now_playing {
        if draft_tracks.iter().any(|t| t.id == cid)
            && (now_playing != prev_playing_id
                || audio.queue_source() == Some(PlaybackSource::Playlist))
        {
            sync_playlist_playback_queue(draft_tracks, audio);
        }
    }

    outcome
}

#[allow(clippy::too_many_arguments)]
fn render_export_footer(
    ui: &mut Ui,
    is_exporting: bool,
    has_tracks: bool,
    show_playlists: bool,
    playlists: &[PlaylistSummary],
    last_undo_label: Option<&str>,
    state: &mut PlaylistViewState,
    outcome: &mut PlaylistPanelOutcome,
) {
    egui::TopBottomPanel::bottom("playlist_export_footer")
        .frame(egui::Frame::none())
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            ui.add_space(4.0);
            full_width_card(ui, |ui| {
                ui.horizontal(|ui| {
                    let batch_checked_ids: Vec<i64> = if show_playlists && state.overview_multi_select {
                        playlists
                            .iter()
                            .filter(|p| state.overview_checked_ids.contains(&p.id))
                            .map(|p| p.id)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let batch_non_empty_count = if show_playlists && state.overview_multi_select {
                        playlists
                            .iter()
                            .filter(|p| {
                                state.overview_checked_ids.contains(&p.id) && p.track_count > 0
                            })
                            .count()
                    } else {
                        0
                    };
                    let in_batch_select = show_playlists && state.overview_multi_select;
                    let can_open_export = !is_exporting
                        && if in_batch_select {
                            batch_non_empty_count > 0
                        } else {
                            has_tracks
                        };
                    ui.add_enabled_ui(can_open_export, |ui| {
                        let btn_text = if is_exporting {
                            "Exporting Set…".to_string()
                        } else if in_batch_select && batch_non_empty_count > 0 {
                            format!(
                                "Export {batch_non_empty_count} Set{}…",
                                if batch_non_empty_count == 1 { "" } else { "s" }
                            )
                        } else {
                            "Export Set Folder…".to_string()
                        };
                        let tooltip = if in_batch_select {
                            "Export all checked playlists into individual subfolders"
                        } else {
                            "Copy or move ordered tracks into a SETS folder or USB drive"
                        };
                        if ui
                            .button(RichText::new(btn_text).strong().color(accent_emerald()))
                            .on_hover_text(tooltip)
                            .clicked()
                        {
                            state.export_move_confirmed = false;
                            if in_batch_select {
                                state.export_batch_playlist_ids = Some(batch_checked_ids);
                            } else {
                                state.export_batch_playlist_ids = None;
                            }
                            state.export_modal_open = true;
                        }
                    });

                    if show_playlists && !playlists.is_empty() {
                        let toggle_lbl = if state.overview_multi_select {
                            "Done Selecting"
                        } else {
                            "Select Sets"
                        };
                        let toggle_resp = ui
                            .selectable_label(
                                state.overview_multi_select,
                                RichText::new(toggle_lbl).size(11.5).strong(),
                            )
                            .on_hover_text(
                                "Show checkboxes on all playlists to export multiple sets at once",
                            );
                        if toggle_resp.clicked() {
                            state.overview_multi_select = !state.overview_multi_select;
                            if !state.overview_multi_select {
                                state.overview_checked_ids.clear();
                                state.overview_last_checked_id = None;
                            }
                        }
                    }

                    if let Some(undo_lbl) = last_undo_label {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Undo")
                                        .size(11.5)
                                        .strong()
                                        .color(accent_amber()),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_text(format!("Undo: {undo_lbl} (Ctrl+Z)"))
                            .clicked()
                        {
                            outcome.trigger_undo = true;
                        }
                    }

                    if let Some(ref exported_dir) = state.last_exported_dir {
                        if exported_dir.exists()
                            && ui_icon_button(
                                ui,
                                UiIcon::OpenFolder,
                                Vec2::new(26.0, 22.0),
                                accent_cyan(),
                            )
                            .on_hover_text(format!("Open {}", exported_dir.display()))
                            .clicked()
                        {
                            open_in_explorer(exported_dir);
                        }
                    }
                });

                if let Some(ref msg) = state.status_banner {
                    ui.add_space(2.0);
                    ui.label(RichText::new(msg).size(11.0).color(accent_cyan()));
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_playlists_overview(
    ui: &mut Ui,
    config: &mut AppConfig,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    draft_tracks: &[TrackRecord],
    is_exporting: bool,
    last_undo_label: Option<&str>,
    panel_has_focus: bool,
    state: &mut PlaylistViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut PlaylistPanelOutcome,
) {
    let existing_pl_ids: HashSet<i64> = playlists.iter().map(|p| p.id).collect();
    state
        .overview_checked_ids
        .retain(|id| existing_pl_ids.contains(id));

    // Keyboard navigation across playlists when Playlists overview has focus
    let modal_open = state.save_as_open
        || state.confirm_delete_id.is_some()
        || state.export_modal_open
        || state.overview_context_menu.is_some();
    if panel_has_focus && !ui.ctx().wants_keyboard_input() && !modal_open && !playlists.is_empty()
    {
        let focused_idx = state
            .focused_overview_playlist_id
            .or(state.active_playlist_id)
            .and_then(|id| playlists.iter().position(|p| p.id == id))
            .unwrap_or(0);
        if ui.input(|i| i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::S)) {
            let next = (focused_idx + 1).min(playlists.len() - 1);
            state.focused_overview_playlist_id = Some(playlists[next].id);
        } else if ui.input(|i| i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::W)) {
            let prev = focused_idx.saturating_sub(1);
            state.focused_overview_playlist_id = Some(playlists[prev].id);
        } else if ui.input(|i| i.key_pressed(egui::Key::Space)) {
            if let Some(pl) = playlists.get(focused_idx).cloned() {
                if state.load_playlist(db, &pl) {
                    state.status_banner = Some(format!(
                        "Selected \"{}\" (Press P to add tracks)",
                        pl.name
                    ));
                    outcome.reload_playlists = true;
                }
            }
        } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if let Some(pl) = playlists.get(focused_idx).cloned() {
                if state.load_playlist(db, &pl) {
                    config.set_builder_show_playlists = false;
                    outcome.config_changed = true;
                    outcome.reload_playlists = true;
                }
            }
        } else if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
            if let Some(pl) = playlists.get(focused_idx) {
                state.confirm_delete_id = Some(pl.id);
            }
        }
    }

    // Quick create bar in Playlists overview
    full_width_card(ui, |ui| {
        ui.horizontal(|ui| {
            let reserve = 24.0 + ui.spacing().item_spacing.x + 12.0;
            let input_w = (ui.available_width() - reserve).max(80.0);
            let mut add_out = egui::TextEdit::singleline(&mut state.new_playlist_input)
                .hint_text("New playlist name (Enter to create)…")
                .desired_width(input_w)
                .show(ui);
            if add_out.response.gained_focus() {
                select_all_text_edit(ui.ctx(), &mut add_out, &state.new_playlist_input);
            }
            let enter = (add_out.response.has_focus() || add_out.response.lost_focus())
                && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter));
            let create_clicked = ui
                .add_enabled_ui(!state.new_playlist_input.trim().is_empty(), |ui| {
                    ui_icon_button(ui, UiIcon::Plus, Vec2::new(24.0, 22.0), accent_emerald())
                })
                .inner
                .on_hover_text("Create playlist")
                .clicked();
            if (create_clicked || enter) && !state.new_playlist_input.trim().is_empty() {
                let name = unique_playlist_name_for_save(&state.new_playlist_input, playlists);
                match db.create_playlist(&name, &[]) {
                    Ok(new_id) => {
                        state.active_playlist_id = Some(new_id);
                        state.active_name = name.clone();
                        state.name_edit_buf = name.clone();
                        state.draft_track_ids.clear();
                        state.new_playlist_input.clear();
                        state.focused_overview_playlist_id = Some(new_id);
                        state.auto_loaded = true;
                        state.status_banner = Some(format!("Created playlist \"{name}\""));
                        if let Ok(Some(snap)) = db.get_playlist_snapshot(new_id) {
                            outcome.pending_undo_entries.push(UndoEntry::new(
                                format!("Create playlist \"{name}\""),
                                vec![UndoOp::PlaylistLifecycle {
                                    snapshot: snap,
                                    existed_before: false,
                                }],
                            ));
                        }
                        outcome.reload_playlists = true;
                    }
                    Err(err) => {
                        state.status_banner = Some(format!("Create failed: {err}"));
                    }
                }
            }
        });
        ui.add_space(2.0);
        ui.label(
            RichText::new("Click box to select P target • Click name or double-click box to open • Drag box to reorder")
                .size(11.0)
                .color(text_muted()),
        );
    });

    ui.add_space(4.0);
    render_export_footer(
        ui,
        is_exporting,
        !draft_tracks.is_empty(),
        true,
        playlists,
        last_undo_label,
        state,
        outcome,
    );

    let list_height = (ui.available_height() - 28.0).max(90.0);
    let mut pending_action: Option<PlaylistOverviewAction> = None;
    let drag_active = egui::DragAndDrop::payload::<TrackDragPayload>(ui.ctx()).is_some();
    let pl_drag_payload =
        egui::DragAndDrop::payload::<PlaylistReorderDragPayload>(ui.ctx());
    let pl_drag_active =
        !drag_active && (pl_drag_payload.is_some() || state.dragging_playlist_idx.is_some());
    let pointer_pos = ui.ctx().input(|i| i.pointer.hover_pos());
    let mut hovered_pl_insert_slot: Option<usize> = None;

    full_width_card(ui, |ui| {
        if playlists.is_empty() && !drag_active {
            ui.set_min_height(list_height);
            ui.vertical_centered(|ui| {
                ui.add_space(24.0);
                ui.label(
                    RichText::new("No playlists yet.")
                        .strong()
                        .color(text_primary()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Type a playlist name above or drag tracks into Set Builder to start one automatically.",
                    )
                    .size(11.5)
                    .color(text_muted()),
                );
            });
        } else {
            if state.overview_multi_select {
                let checked_tracks: usize = playlists
                    .iter()
                    .filter(|p| state.overview_checked_ids.contains(&p.id))
                    .map(|p| p.track_count)
                    .sum();
                let checked_secs: f64 = playlists
                    .iter()
                    .filter(|p| state.overview_checked_ids.contains(&p.id))
                    .map(|p| p.total_duration_secs)
                    .sum();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .small_button("All")
                        .on_hover_text("Check all playlists")
                        .clicked()
                    {
                        for p in playlists {
                            state.overview_checked_ids.insert(p.id);
                        }
                    }
                    if ui
                        .small_button("Non-Empty")
                        .on_hover_text("Check all playlists that contain at least 1 track")
                        .clicked()
                    {
                        state.overview_checked_ids.clear();
                        for p in playlists.iter().filter(|p| p.track_count > 0) {
                            state.overview_checked_ids.insert(p.id);
                        }
                    }
                    if ui
                        .small_button("Clear")
                        .on_hover_text("Uncheck all playlists")
                        .clicked()
                    {
                        state.overview_checked_ids.clear();
                        state.overview_last_checked_id = None;
                    }
                    ui.label(
                        RichText::new(format!(
                            "{} checked • {} track(s) • {}",
                            state.overview_checked_ids.len(),
                            checked_tracks,
                            format_duration_compact(checked_secs)
                        ))
                        .size(11.0)
                        .color(accent_cyan()),
                    );
                });
                ui.add_space(4.0);
            }

            let scroll_max_h = if state.overview_multi_select {
                (list_height - 26.0).max(70.0)
            } else {
                list_height
            };
            ScrollArea::vertical()
                .id_salt("playlist_overview_cards_scroll")
                .max_height(scroll_max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let row_font = list_text_size();
                    let sub_font = list_text_secondary_size();
                    let count = playlists.len();
                    let pad_width = if count >= 100 { 3 } else { 2 };

                    let scroll_row_w = (ui.available_width() - 12.0).max(160.0);
                    let card_inner_w = (scroll_row_w - 16.0).max(132.0);
                    let shift_down = ui.ctx().input(|i| i.modifiers.shift);

                    for (idx, pl) in playlists.iter().enumerate() {
                        let pl_col = playlist_display_color(pl);
                        let is_active = state.active_playlist_id == Some(pl.id);
                        let is_checked = state.overview_multi_select
                            && state.overview_checked_ids.contains(&pl.id);
                        let is_kbd_focused = state.focused_overview_playlist_id == Some(pl.id);
                        let is_reorder_src = pl_drag_active
                            && (state.dragging_playlist_idx == Some(idx)
                                || pl_drag_payload
                                    .as_ref()
                                    .is_some_and(|p| p.playlist_id == pl.id));
                        let base_fill = if is_reorder_src {
                            tint_surface(pl_col, 0.28)
                        } else if is_active {
                            tint_surface(pl_col, 0.22)
                        } else if is_checked {
                            tint_surface(pl_col, 0.14)
                        } else if is_kbd_focused {
                            tint_surface(pl_col, 0.11)
                        } else {
                            tint_surface(pl_col, 0.06)
                        };
                        let border_stroke = if is_reorder_src || is_active {
                            Stroke::new(2.0_f32, pl_col)
                        } else if is_checked {
                            Stroke::new(1.5_f32, accent_emerald())
                        } else if is_kbd_focused {
                            Stroke::new(1.25_f32, pl_col.gamma_multiply(0.75))
                        } else {
                            Stroke::new(1.0_f32, pl_col.gamma_multiply(0.28))
                        };

                        let box_h_id = ui.make_persistent_id(("playlist_box_h", pl.id));
                        let prev_h = ui.ctx().data(|d| d.get_temp::<f32>(box_h_id)).unwrap_or(46.0);
                        let predicted_rect = egui::Rect::from_min_size(
                            ui.cursor().min,
                            Vec2::new(scroll_row_w, prev_h),
                        );
                        let box_id = ui.make_persistent_id(("playlist_box_interact", pl.id));
                        let box_resp = ui
                            .interact(predicted_rect, box_id, egui::Sense::click_and_drag())
                            .on_hover_cursor(if pl_drag_active {
                                egui::CursorIcon::Grabbing
                            } else {
                                egui::CursorIcon::Grab
                            })
                            .on_hover_text(if idx < 10 {
                                let k = if idx == 9 { 0 } else { idx + 1 };
                                format!(
                                    "Click box to select \"{}\" as P target • Double-click box or click name to open • Drag to reorder • Alt+{k} select • Ctrl+{k} add track",
                                    pl.name
                                )
                            } else {
                                format!(
                                    "Click box to select \"{}\" as P target • Double-click box or click name to open • Drag to reorder • Right-click to customize",
                                    pl.name
                                )
                            });

                        let card_resp = egui::Frame::none()
                            .fill(base_fill)
                            .stroke(border_stroke)
                            .rounding(Rounding::same(5.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                            .show(ui, |ui| {
                                ui.set_width(card_inner_w);
                                let actions_w = if pl.track_count > 0 { 70.0_f32 } else { 47.0_f32 };
                                let (click_resp, ()) = render_split_top_row(
                                    ui,
                                    actions_w,
                                    |ui| {
                                        if state.overview_multi_select {
                                            let mut checked =
                                                state.overview_checked_ids.contains(&pl.id);
                                            if ui
                                                .checkbox(&mut checked, "")
                                                .on_hover_text(
                                                    "Include playlist in multi-set export (Shift+click for range)",
                                                )
                                                .changed()
                                            {
                                                if shift_down {
                                                    if let Some(anchor_id) =
                                                        state.overview_last_checked_id
                                                    {
                                                        if let (Some(a), Some(b)) = (
                                                            playlists
                                                                .iter()
                                                                .position(|p| p.id == anchor_id),
                                                            Some(idx),
                                                        ) {
                                                            let (lo, hi) =
                                                                if a <= b { (a, b) } else { (b, a) };
                                                            for p in &playlists[lo..=hi] {
                                                                if checked {
                                                                    state
                                                                        .overview_checked_ids
                                                                        .insert(p.id);
                                                                } else {
                                                                    state
                                                                        .overview_checked_ids
                                                                        .remove(&p.id);
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                if checked {
                                                    state.overview_checked_ids.insert(pl.id);
                                                } else {
                                                    state.overview_checked_ids.remove(&pl.id);
                                                }
                                                state.overview_last_checked_id = Some(pl.id);
                                            }
                                        }

                                        let (dot_r, _) = ui.allocate_exact_size(
                                            Vec2::new(10.0, 14.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(dot_r.center(), 4.2, pl_col);

                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{:0width$}",
                                                    idx + 1,
                                                    width = pad_width
                                                ))
                                                .monospace()
                                                .size(sub_font)
                                                .color(pl_col),
                                            )
                                            .selectable(false),
                                        );

                                        let name_rt = RichText::new(&pl.name)
                                            .strong()
                                            .size(row_font)
                                            .color(text_primary());
                                        let name_w = (ui.available_width() - 2.0).max(40.0);
                                        ui.allocate_ui(Vec2::new(name_w, 19.0), |ui| {
                                            ui.set_max_width(name_w);
                                            ui.add(
                                                egui::Label::new(name_rt)
                                                    .wrap()
                                                    .selectable(false)
                                                    .sense(egui::Sense::click_and_drag()),
                                            )
                                        })
                                        .inner
                                    },
                                    |ui| {
                                        if ui_icon_button(
                                            ui,
                                            UiIcon::Trash,
                                            Vec2::new(20.0, 19.0),
                                            text_muted(),
                                        )
                                        .on_hover_text(format!("Delete \"{}\"", pl.name))
                                        .clicked()
                                        {
                                            pending_action =
                                                Some(PlaylistOverviewAction::Delete(pl.id));
                                        }
                                        if pl.track_count > 0
                                            && ui_icon_button(
                                                ui,
                                                UiIcon::Export,
                                                Vec2::new(20.0, 19.0),
                                                text_muted(),
                                            )
                                            .on_hover_text(format!("Export \"{}\"", pl.name))
                                            .clicked()
                                        {
                                            pending_action = Some(
                                                PlaylistOverviewAction::OpenExport(pl.clone()),
                                            );
                                        }
                                        if ui_icon_button(
                                            ui,
                                            UiIcon::OpenFolder,
                                            Vec2::new(20.0, 19.0),
                                            pl_col,
                                        )
                                        .on_hover_text("Open tracks")
                                        .clicked()
                                        {
                                            pending_action = Some(
                                                PlaylistOverviewAction::OpenTracks(pl.clone()),
                                            );
                                        }
                                    },
                                );
                                let name_tip = if idx < 10 {
                                    let k = if idx == 9 { 0 } else { idx + 1 };
                                    format!(
                                        "Click name to open \"{}\" • Drag to reorder • Alt+{k} select • Ctrl+{k} add track",
                                        pl.name
                                    )
                                } else {
                                    format!(
                                        "Click name to open \"{}\" • Drag to reorder • Right-click to change color or manage",
                                        pl.name
                                    )
                                };
                                let click_resp = click_resp
                                    .on_hover_cursor(if pl_drag_active {
                                        egui::CursorIcon::Grabbing
                                    } else {
                                        egui::CursorIcon::PointingHand
                                    })
                                    .on_hover_text(name_tip);
                                if click_resp.clicked() {
                                    set_set_builder_focused(ui.ctx(), true);
                                    state.focused_overview_playlist_id = Some(pl.id);
                                    pending_action =
                                        Some(PlaylistOverviewAction::OpenTracks(pl.clone()));
                                }

                                ui.horizontal(|ui| {
                                    let indent = if state.overview_multi_select { 52.0 } else { 28.0 };
                                    ui.add_space(indent);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{} track(s) • {}",
                                                pl.track_count,
                                                format_duration_compact(pl.total_duration_secs)
                                            ))
                                            .monospace()
                                            .size(sub_font)
                                            .color(text_muted()),
                                        )
                                        .selectable(false),
                                    );
                                    if is_active {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("• Selected (P)")
                                                    .size(sub_font)
                                                    .strong()
                                                    .color(pl_col),
                                            )
                                            .selectable(false),
                                        );
                                    }
                                });

                                if !drag_active
                                    && !pl_drag_active
                                    && (click_resp.drag_started() || box_resp.drag_started())
                                {
                                    set_set_builder_focused(ui.ctx(), true);
                                    state.focused_overview_playlist_id = Some(pl.id);
                                    state.dragging_playlist_idx = Some(idx);
                                    egui::DragAndDrop::set_payload(
                                        ui.ctx(),
                                        PlaylistReorderDragPayload {
                                            playlist_id: pl.id,
                                            name: pl.name.clone(),
                                            color: pl_col,
                                        },
                                    );
                                }
                                if click_resp.secondary_clicked() {
                                    set_set_builder_focused(ui.ctx(), true);
                                    state.focused_overview_playlist_id = Some(pl.id);
                                    let pos = click_resp
                                        .interact_pointer_pos()
                                        .unwrap_or(click_resp.rect.left_bottom());
                                    state.overview_context_menu =
                                        Some(PlaylistOverviewContextMenu {
                                            pos,
                                            playlist: pl.clone(),
                                            picker_rgb: [pl_col.r(), pl_col.g(), pl_col.b()],
                                            hex_input: pl
                                                .color_hex
                                                .clone()
                                                .unwrap_or_else(|| format_hex_rgb(pl_col)),
                                            just_opened: true,
                                        });
                                }
                            });

                        let card_rect = card_resp.response.rect;
                        ui.ctx().data_mut(|d| d.insert_temp(box_h_id, card_rect.height()));

                        // Left colored strip inside card
                        let bar_w = if is_active { 5.5_f32 } else { 3.5_f32 };
                        let bar_rect = egui::Rect::from_min_max(
                            egui::pos2(card_rect.left() + 1.0, card_rect.top() + 2.0),
                            egui::pos2(card_rect.left() + 1.0 + bar_w, card_rect.bottom() - 2.0),
                        );
                        ui.painter()
                            .rect_filled(bar_rect, Rounding::same(2.0), pl_col);

                        if box_resp.double_clicked() {
                            set_set_builder_focused(ui.ctx(), true);
                            state.focused_overview_playlist_id = Some(pl.id);
                            pending_action =
                                Some(PlaylistOverviewAction::OpenTracks(pl.clone()));
                        } else if box_resp.clicked() {
                            set_set_builder_focused(ui.ctx(), true);
                            state.focused_overview_playlist_id = Some(pl.id);
                            pending_action =
                                Some(PlaylistOverviewAction::SelectPlaylist(pl.clone()));
                        }

                        // Also allow right-clicking anywhere on the box
                        if box_resp.secondary_clicked() || card_resp.response.secondary_clicked() {
                            set_set_builder_focused(ui.ctx(), true);
                            state.focused_overview_playlist_id = Some(pl.id);
                            let pos = box_resp
                                .interact_pointer_pos()
                                .or_else(|| card_resp.response.interact_pointer_pos())
                                .unwrap_or(card_rect.center());
                            state.overview_context_menu = Some(PlaylistOverviewContextMenu {
                                pos,
                                playlist: pl.clone(),
                                picker_rgb: [pl_col.r(), pl_col.g(), pl_col.b()],
                                hex_input: pl
                                    .color_hex
                                    .clone()
                                    .unwrap_or_else(|| format_hex_rgb(pl_col)),
                                just_opened: true,
                            });
                        }

                        if drag_active && pointer_in_rect(ui.ctx(), card_rect) {
                            ui.painter().rect_filled(
                                card_rect,
                                Rounding::same(5.0),
                                tint_surface(accent_emerald(), 0.22),
                            );
                            ui.painter().rect_stroke(
                                card_rect,
                                Rounding::same(5.0),
                                Stroke::new(2.0_f32, accent_emerald()),
                            );
                            if ui.ctx().input(|i| i.pointer.any_released()) {
                                if let Some(dropped) =
                                    egui::DragAndDrop::take_payload::<TrackDragPayload>(ui.ctx())
                                {
                                    let from_other = dropped.from_playlist_id;
                                    let dst_before = db
                                        .get_playlist_snapshot(pl.id)
                                        .ok()
                                        .flatten()
                                        .map(|s| s.track_ids)
                                        .unwrap_or_default();
                                    match db.append_tracks_to_playlist(pl.id, &dropped.track_ids) {
                                        Ok((added, skipped)) => {
                                            let mut ops = Vec::new();
                                            if added > 0 {
                                                let dst_after = db
                                                    .get_playlist_snapshot(pl.id)
                                                    .ok()
                                                    .flatten()
                                                    .map(|s| s.track_ids)
                                                    .unwrap_or_default();
                                                if dst_before != dst_after {
                                                    ops.push(UndoOp::PlaylistItemsChange {
                                                        playlist_id: pl.id,
                                                        before_track_ids: dst_before,
                                                        after_track_ids: dst_after,
                                                    });
                                                }
                                            }
                                            // If Shift is held while dragging from one playlist to another, move instead of copy
                                            let move_mode = ui.ctx().input(|i| i.modifiers.shift)
                                                && from_other.is_some_and(|fid| fid != pl.id);
                                            if move_mode {
                                                if let Some(src_pid) = from_other {
                                                    let src_before = db
                                                        .get_playlist_snapshot(src_pid)
                                                        .ok()
                                                        .flatten()
                                                        .map(|s| s.track_ids)
                                                        .unwrap_or_default();
                                                    let _ = db.remove_tracks_from_playlist(
                                                        src_pid,
                                                        &dropped.track_ids,
                                                    );
                                                    if state.active_playlist_id == Some(src_pid) {
                                                        state.remove_track_ids(&dropped.track_ids);
                                                    }
                                                    let src_after = db
                                                        .get_playlist_snapshot(src_pid)
                                                        .ok()
                                                        .flatten()
                                                        .map(|s| s.track_ids)
                                                        .unwrap_or_default();
                                                    if src_before != src_after {
                                                        ops.push(UndoOp::PlaylistItemsChange {
                                                            playlist_id: src_pid,
                                                            before_track_ids: src_before,
                                                            after_track_ids: src_after,
                                                        });
                                                    }
                                                }
                                            }
                                            if !ops.is_empty() {
                                                let verb = if move_mode { "Move" } else { "Add" };
                                                outcome.pending_undo_entries.push(UndoEntry::new(
                                                    format!(
                                                        "{verb} {} track(s) -> \"{}\"",
                                                        dropped.track_ids.len(),
                                                        pl.name
                                                    ),
                                                    ops,
                                                ));
                                            }
                                            if is_active && added > 0 {
                                                let _ = state.load_playlist(db, pl);
                                            }
                                            let verb = if move_mode { "Moved" } else { "Added" };
                                            let msg = match (added, skipped) {
                                                (0, _) => {
                                                    format!("Track(s) already in \"{}\"", pl.name)
                                                }
                                                (a, 0) => format!("{verb} {a} track(s) -> \"{}\"", pl.name),
                                                (a, s) => format!(
                                                    "{verb} {a} track(s) -> \"{}\" ({s} already in set)",
                                                    pl.name
                                                ),
                                            };
                                            state.dragging_reorder_idx = None;
                                            state.status_banner = Some(msg);
                                            outcome.reload_playlists = true;
                                        }
                                        Err(err) => {
                                            state.status_banner =
                                                Some(format!("Add to playlist failed: {err}"));
                                        }
                                    }
                                }
                            }
                        }

                        if pl_drag_active {
                            if let Some(mpos) = pointer_pos {
                                if card_rect.expand2(egui::vec2(6.0, 3.0)).contains(mpos) {
                                    let insert_after = mpos.y >= card_rect.center().y;
                                    let target_slot = if insert_after { idx + 1 } else { idx };
                                    hovered_pl_insert_slot = Some(target_slot);
                                    let line_y = if insert_after {
                                        card_rect.bottom()
                                    } else {
                                        card_rect.top()
                                    };
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(card_rect.left() + 4.0, line_y),
                                            egui::pos2(card_rect.right() - 4.0, line_y),
                                        ],
                                        Stroke::new(2.5_f32, accent_cyan()),
                                    );
                                    ui.painter().circle_filled(
                                        egui::pos2(card_rect.left() + 6.0, line_y),
                                        3.5,
                                        accent_cyan(),
                                    );
                                }
                            }
                        }

                        ui.add_space(4.0);
                    }

                    if drag_active {
                        ui.add_space(4.0);
                        let new_drop_resp = egui::Frame::none()
                            .fill(tint_surface(accent_cyan(), 0.08))
                            .stroke(Stroke::new(1.5_f32, accent_cyan()))
                            .rounding(Rounding::same(6.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 10.0))
                            .show(ui, |ui| {
                                ui.set_width(card_inner_w);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("+ Drop here to create a new playlist")
                                            .size(11.5)
                                            .strong()
                                            .color(accent_cyan()),
                                    );
                                });
                            });
                        let rect = new_drop_resp.response.rect;
                        if pointer_in_rect(ui.ctx(), rect) {
                            ui.painter().rect_stroke(
                                rect,
                                Rounding::same(6.0),
                                Stroke::new(2.0_f32, accent_emerald()),
                            );
                            if ui.ctx().input(|i| i.pointer.any_released()) {
                                if let Some(dropped) =
                                    egui::DragAndDrop::take_payload::<TrackDragPayload>(ui.ctx())
                                {
                                    let name = next_available_set_name(playlists);
                                    match db.create_playlist(&name, &dropped.track_ids) {
                                        Ok(new_id) => {
                                            state.active_playlist_id = Some(new_id);
                                            state.active_name = name.clone();
                                            state.name_edit_buf = name.clone();
                                            state.draft_track_ids = dropped.track_ids.clone();
                                            state.dragging_reorder_idx = None;
                                            state.auto_loaded = true;
                                            state.status_banner = Some(format!(
                                                "Created \"{name}\" ({} track(s))",
                                                state.draft_track_ids.len()
                                            ));
                                            if let Ok(Some(snap)) = db.get_playlist_snapshot(new_id) {
                                                outcome.pending_undo_entries.push(UndoEntry::new(
                                                    format!("Create playlist \"{name}\""),
                                                    vec![UndoOp::PlaylistLifecycle {
                                                        snapshot: snap,
                                                        existed_before: false,
                                                    }],
                                                ));
                                            }
                                            outcome.reload_playlists = true;
                                        }
                                        Err(err) => {
                                            state.status_banner =
                                                Some(format!("Create playlist failed: {err}"));
                                        }
                                    }
                                }
                            }
                        }
                    }
                });

            if pl_drag_active {
                if let (Some(payload), Some(mpos)) = (pl_drag_payload.as_ref(), pointer_pos) {
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Id::new("playlist_reorder_drag_ghost"),
                    ));
                    let badge_pos = egui::pos2(mpos.x + 14.0, mpos.y + 12.0);
                    let galley = painter.layout_no_wrap(
                        payload.name.clone(),
                        egui::FontId::proportional(12.0),
                        text_primary(),
                    );
                    let badge_size = egui::vec2(galley.size().x + 24.0, galley.size().y + 10.0);
                    let badge_rect = egui::Rect::from_min_size(badge_pos, badge_size);
                    painter.rect_filled(badge_rect, Rounding::same(6.0), bg_elevated());
                    painter.rect_stroke(
                        badge_rect,
                        Rounding::same(6.0),
                        Stroke::new(1.5_f32, payload.color),
                    );
                    painter.circle_filled(
                        egui::pos2(badge_rect.left() + 10.0, badge_rect.center().y),
                        4.0,
                        payload.color,
                    );
                    painter.galley(
                        egui::pos2(badge_rect.left() + 18.0, badge_rect.top() + 5.0),
                        galley,
                        text_primary(),
                    );
                }

                if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                    state.dragging_playlist_idx = None;
                    let _ = egui::DragAndDrop::take_payload::<PlaylistReorderDragPayload>(ui.ctx());
                } else if ui.ctx().input(|i| i.pointer.any_released()) {
                    let from_idx = state.dragging_playlist_idx.take();
                    let _ = egui::DragAndDrop::take_payload::<PlaylistReorderDragPayload>(ui.ctx());
                    if let (Some(from_idx), Some(insert_before)) =
                        (from_idx, hovered_pl_insert_slot)
                    {
                        pending_action = Some(PlaylistOverviewAction::Reorder {
                            from_idx,
                            insert_before,
                        });
                    }
                }
            }
        }
    });

    if let Some(action) = pending_action {
        match action {
            PlaylistOverviewAction::SelectPlaylist(pl) => {
                if state.load_playlist(db, &pl) {
                    state.status_banner = Some(format!(
                        "Selected \"{}\" (Press P to add tracks)",
                        pl.name
                    ));
                    outcome.reload_playlists = true;
                }
            }
            PlaylistOverviewAction::OpenTracks(pl) => {
                if state.load_playlist(db, &pl) {
                    config.set_builder_show_playlists = false;
                    outcome.config_changed = true;
                    outcome.reload_playlists = true;
                }
            }
            PlaylistOverviewAction::OpenExport(pl) => {
                if state.load_playlist(db, &pl) {
                    state.export_move_confirmed = false;
                    state.export_batch_playlist_ids = None;
                    state.export_modal_open = true;
                    outcome.reload_playlists = true;
                }
            }
            PlaylistOverviewAction::Delete(pid) => {
                state.confirm_delete_id = Some(pid);
            }
            PlaylistOverviewAction::Reorder {
                from_idx,
                insert_before,
            } => {
                let current_ids: Vec<i64> = playlists.iter().map(|p| p.id).collect();
                if let Some(new_ids) =
                    compute_playlist_reorder(&current_ids, from_idx, insert_before)
                {
                    match db.reorder_playlists(&new_ids) {
                        Ok(()) => {
                            if let Some(moved) = playlists.get(from_idx) {
                                state.focused_overview_playlist_id = Some(moved.id);
                            }
                            if current_ids != new_ids {
                                outcome.pending_undo_entries.push(UndoEntry::new(
                                    "Reorder playlists",
                                    vec![UndoOp::PlaylistOrderChange {
                                        before_ids: current_ids,
                                        after_ids: new_ids,
                                    }],
                                ));
                            }
                            outcome.reload_playlists = true;
                        }
                        Err(err) => {
                            state.status_banner =
                                Some(format!("Reorder playlists failed: {err}"));
                        }
                    }
                }
            }
        }
    }

    render_overview_context_menu(ui.ctx(), config, db, playlists, state, outcome);
    render_save_as_modal(ui.ctx(), db, playlists, state, outcome);
    render_delete_modal(ui.ctx(), db, playlists, state, outcome);
    render_export_modal(
        ui.ctx(),
        config,
        db,
        playlists,
        draft_tracks,
        is_exporting,
        state,
        audio,
        engine,
        outcome,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_track_context_menu(
    ctx: &egui::Context,
    config: &AppConfig,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    draft_tracks: &[TrackRecord],
    visible_ids: &[i64],
    state: &mut PlaylistViewState,
    audio: &mut AudioPlayer,
    outcome: &mut PlaylistPanelOutcome,
) {
    let Some(mut menu) = state.track_context_menu.take() else {
        return;
    };

    let mut close_menu = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close_menu = true;
    }

    let other_playlists: Vec<&PlaylistSummary> = playlists
        .iter()
        .filter(|p| Some(p.id) != state.active_playlist_id)
        .collect();

    let area_resp = egui::Area::new(egui::Id::new("playlist_track_context_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(menu.pos)
        .constrain(true)
        .show(ctx, |ui| {
            context_menu_frame().show(ui, |ui| {
                ui.set_width(250.0);
                let header = if menu.target_ids.len() == 1 {
                    menu.primary_label.clone()
                } else {
                    format!("{} selected track(s)", menu.target_ids.len())
                };
                ui.label(
                    RichText::new(header)
                        .strong()
                        .size(12.5)
                        .color(text_primary()),
                );
                ui.add_space(4.0);

                let is_playing = audio.current_track_id() == Some(menu.primary_track_id);
                let play_lbl = if is_playing {
                    "Stop Preview"
                } else {
                    "Play Preview"
                };
                if ui.selectable_label(false, play_lbl).clicked() {
                    if is_playing {
                        audio.stop();
                    } else {
                        sync_playlist_playback_queue(draft_tracks, audio);
                        audio.play_track(
                            menu.primary_track_id,
                            Path::new(&menu.primary_path),
                            menu.primary_duration,
                            config.needle_drop_preview,
                        );
                    }
                    close_menu = true;
                }

                if ui.selectable_label(false, "Show on Sound Map").clicked() {
                    outcome.locate_on_sonic_map = Some(menu.primary_track_id);
                    close_menu = true;
                }

                if ui.selectable_label(false, "Edit Audio Tags…").clicked() {
                    outcome.edit_tags_track_ids = menu.target_ids.clone();
                    close_menu = true;
                }

                ui.separator();

                let copy_arrow = if menu.copy_submenu_open { "v" } else { ">" };
                if ui
                    .selectable_label(
                        menu.copy_submenu_open,
                        format!("{copy_arrow} Copy to Playlist…"),
                    )
                    .clicked()
                {
                    menu.copy_submenu_open = !menu.copy_submenu_open;
                    menu.move_submenu_open = false;
                }
                if menu.copy_submenu_open {
                    render_playlist_target_picker(
                        ui,
                        &other_playlists,
                        "copy_pl_scroll",
                        |target_pl| {
                            match append_tracks_to_playlist_with_undo(
                                db,
                                target_pl.id,
                                format!(
                                    "Copy {} track(s) -> \"{}\"",
                                    menu.target_ids.len(),
                                    target_pl.name
                                ),
                                &menu.target_ids,
                            ) {
                                Ok(((added, skipped), undo_opt)) => {
                                    if let Some(entry) = undo_opt {
                                        outcome.pending_undo_entries.push(entry);
                                    }
                                    state.status_banner = Some(match (added, skipped) {
                                        (0, _) => format!("Already in \"{}\"", target_pl.name),
                                        (a, _) => format!(
                                            "Copied {a} track(s) -> \"{}\"",
                                            target_pl.name
                                        ),
                                    });
                                    outcome.reload_playlists = true;
                                }
                                Err(err) => {
                                    state.status_banner = Some(format!("Copy failed: {err}"));
                                }
                            }
                            close_menu = true;
                        },
                    );
                }

                let move_arrow = if menu.move_submenu_open { "v" } else { ">" };
                if ui
                    .selectable_label(
                        menu.move_submenu_open,
                        format!("{move_arrow} Move to Playlist…"),
                    )
                    .clicked()
                {
                    menu.move_submenu_open = !menu.move_submenu_open;
                    menu.copy_submenu_open = false;
                }
                if menu.move_submenu_open {
                    render_playlist_target_picker(
                        ui,
                        &other_playlists,
                        "move_pl_scroll",
                        |target_pl| {
                            let dst_before = db
                                .get_playlist_snapshot(target_pl.id)
                                .ok()
                                .flatten()
                                .map(|s| s.track_ids)
                                .unwrap_or_default();
                            match db.append_tracks_to_playlist(target_pl.id, &menu.target_ids) {
                                Ok((added, _)) => {
                                    let src_before = state.draft_track_ids.clone();
                                    let was_uncreated = state.active_playlist_id.is_none();
                                    state.remove_track_ids(&menu.target_ids);
                                    state.persist_active_playlist(db, playlists);
                                    let mut ops = Vec::new();
                                    if added > 0 {
                                        let dst_after = db
                                            .get_playlist_snapshot(target_pl.id)
                                            .ok()
                                            .flatten()
                                            .map(|s| s.track_ids)
                                            .unwrap_or_default();
                                        if dst_before != dst_after {
                                            ops.push(UndoOp::PlaylistItemsChange {
                                                playlist_id: target_pl.id,
                                                before_track_ids: dst_before,
                                                after_track_ids: dst_after,
                                            });
                                        }
                                    }
                                    if !was_uncreated {
                                        if let Some(src_pid) = state.active_playlist_id {
                                            if src_before != state.draft_track_ids {
                                                ops.push(UndoOp::PlaylistItemsChange {
                                                    playlist_id: src_pid,
                                                    before_track_ids: src_before,
                                                    after_track_ids: state.draft_track_ids.clone(),
                                                });
                                            }
                                        }
                                    }
                                    if !ops.is_empty() {
                                        outcome.pending_undo_entries.push(UndoEntry::new(
                                            format!(
                                                "Move {} track(s) \"{}\" -> \"{}\"",
                                                menu.target_ids.len(),
                                                state.active_name,
                                                target_pl.name
                                            ),
                                            ops,
                                        ));
                                    }
                                    state.status_banner = Some(format!(
                                        "Moved {} track(s) -> \"{}\" (Ctrl+Z to Undo){}",
                                        menu.target_ids.len(),
                                        target_pl.name,
                                        if added == 0 { " (already present)" } else { "" }
                                    ));
                                    outcome.reload_playlists = true;
                                }
                                Err(err) => {
                                    state.status_banner = Some(format!("Move failed: {err}"));
                                }
                            }
                            close_menu = true;
                        },
                    );
                }

                ui.separator();

                if menu.target_ids.len() == 1 {
                    if menu.primary_idx > 0
                        && ui.selectable_label(false, "Move to Top").clicked()
                    {
                        let before = state.draft_track_ids.clone();
                        if state.move_item_to(menu.primary_idx, 0) {
                            persist_with_items_undo(
                                state,
                                db,
                                playlists,
                                outcome,
                                format!("Move track to top in \"{}\"", state.active_name),
                                before,
                            );
                            outcome.reload_playlists = true;
                        }
                        close_menu = true;
                    }
                    if menu.primary_idx + 1 < state.draft_track_ids.len()
                        && ui.selectable_label(false, "Move to Bottom").clicked()
                    {
                        let before = state.draft_track_ids.clone();
                        let end = state.draft_track_ids.len();
                        if state.move_item_to(menu.primary_idx, end) {
                            persist_with_items_undo(
                                state,
                                db,
                                playlists,
                                outcome,
                                format!("Move track to bottom in \"{}\"", state.active_name),
                                before,
                            );
                            outcome.reload_playlists = true;
                        }
                        close_menu = true;
                    }
                }

                if let Some(parent) = Path::new(&menu.primary_path).parent() {
                    if ui.selectable_label(false, "Show in Explorer").clicked() {
                        open_in_explorer(parent);
                        close_menu = true;
                    }
                }
                ui.separator();
                if ui
                    .selectable_label(
                        false,
                        RichText::new("Remove from Set (Del)").color(accent_red()),
                    )
                    .clicked()
                {
                    let before = state.draft_track_ids.clone();
                    let removed_n = menu.target_ids.len();
                    delete_playlist_tracks_with_autoplay(
                        &menu.target_ids,
                        visible_ids,
                        draft_tracks,
                        state,
                        config,
                        audio,
                    );
                    persist_with_items_undo(
                        state,
                        db,
                        playlists,
                        outcome,
                        format!("Remove {removed_n} track(s) from \"{}\"", state.active_name),
                        before,
                    );
                    state.status_banner = Some(format!(
                        "Removed {removed_n} track(s) from \"{}\" (Ctrl+Z to Undo)",
                        state.active_name
                    ));
                    outcome.reload_playlists = true;
                    close_menu = true;
                }
            });
        });

    if !menu.just_opened
        && ctx.input(|i| i.pointer.any_click())
        && !area_resp.response.contains_pointer()
    {
        close_menu = true;
    }

    if !close_menu {
        menu.just_opened = false;
        state.track_context_menu = Some(menu);
    }
}

fn render_playlist_target_picker(
    ui: &mut Ui,
    targets: &[&PlaylistSummary],
    id_salt: &str,
    mut on_pick: impl FnMut(&PlaylistSummary),
) {
    egui::Frame::none()
        .fill(bg_elevated())
        .stroke(Stroke::new(1.0_f32, border_subtle()))
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin::same(4.0))
        .show(ui, |ui| {
            ui.set_min_width(222.0);
            if targets.is_empty() {
                ui.label(
                    RichText::new("No other playlists yet")
                        .size(11.0)
                        .color(text_muted()),
                );
            } else {
                ScrollArea::vertical()
                    .id_salt(id_salt)
                    .max_height(120.0)
                    .show(ui, |ui| {
                        for pl in targets {
                            let col = playlist_display_color(pl);
                            ui.horizontal(|ui| {
                                let (dr, _) = ui.allocate_exact_size(
                                    Vec2::new(8.0, 14.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dr.center(), 3.6, col);
                                if ui
                                    .selectable_label(
                                        false,
                                        format!("{} ({})", pl.name, pl.track_count),
                                    )
                                    .clicked()
                                {
                                    on_pick(pl);
                                }
                            });
                        }
                    });
            }
        });
}

fn render_overview_context_menu(
    ctx: &egui::Context,
    config: &mut AppConfig,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    state: &mut PlaylistViewState,
    outcome: &mut PlaylistPanelOutcome,
) {
    let Some(mut menu) = state.overview_context_menu.take() else {
        return;
    };

    let mut close_menu = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close_menu = true;
    }

    let area_resp = egui::Area::new(egui::Id::new("playlist_overview_context_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(menu.pos)
        .constrain(true)
        .show(ctx, |ui| {
            context_menu_frame().show(ui, |ui| {
                ui.set_width(252.0);
                let current_col = playlist_display_color(&menu.playlist);
                ui.horizontal(|ui| {
                    let (dr, _) =
                        ui.allocate_exact_size(Vec2::new(10.0, 16.0), egui::Sense::hover());
                    ui.painter().circle_filled(dr.center(), 4.5, current_col);
                    ui.label(
                        RichText::new(&menu.playlist.name)
                            .strong()
                            .size(12.5)
                            .color(text_primary()),
                    );
                });
                ui.add_space(4.0);

                ui.label(
                    RichText::new("Playlist Color")
                        .size(11.0)
                        .color(text_muted()),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                    for hex in PLAYLIST_SWATCHES {
                        if let Some(swatch) = parse_hex_rgb(hex) {
                            let is_cur = menu
                                .playlist
                                .color_hex
                                .as_deref()
                                .is_some_and(|c| c.eq_ignore_ascii_case(hex));
                            let (sr, resp) = ui
                                .allocate_exact_size(Vec2::new(18.0, 18.0), egui::Sense::click())
                                .on_hover_text_pair(hex);
                            let _ = &resp;
                            ui.painter().circle_filled(sr.center(), 7.5, swatch);
                            if is_cur || resp.hovered() {
                                ui.painter().circle_stroke(
                                    sr.center(),
                                    8.5,
                                    Stroke::new(1.5_f32, text_primary()),
                                );
                            }
                            if resp.clicked() {
                                let prev_col = menu.playlist.color_hex.clone();
                                if db.set_playlist_color(menu.playlist.id, Some(hex)).is_ok() {
                                    outcome.pending_undo_entries.push(UndoEntry::new(
                                        format!("Change color of \"{}\"", menu.playlist.name),
                                        vec![UndoOp::PlaylistMetaChange {
                                            playlist_id: menu.playlist.id,
                                            before_name: menu.playlist.name.clone(),
                                            after_name: menu.playlist.name.clone(),
                                            before_color: prev_col,
                                            after_color: Some(hex.to_string()),
                                        }],
                                    ));
                                    menu.playlist.color_hex = Some(hex.to_string());
                                    menu.picker_rgb = [swatch.r(), swatch.g(), swatch.b()];
                                    menu.hex_input = hex.to_string();
                                    outcome.reload_playlists = true;
                                }
                            }
                        }
                    }
                });

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Custom:").size(11.5).color(text_muted()));
                    let mut picker_col = Color32::from_rgb(
                        menu.picker_rgb[0],
                        menu.picker_rgb[1],
                        menu.picker_rgb[2],
                    );
                    if egui::color_picker::color_edit_button_srgba(
                        ui,
                        &mut picker_col,
                        egui::color_picker::Alpha::Opaque,
                    )
                    .changed()
                    {
                        let prev_col = menu.playlist.color_hex.clone();
                        menu.picker_rgb = [picker_col.r(), picker_col.g(), picker_col.b()];
                        let hex = format_hex_rgb(picker_col);
                        menu.hex_input = hex.clone();
                        if db.set_playlist_color(menu.playlist.id, Some(&hex)).is_ok() {
                            outcome.pending_undo_entries.push(UndoEntry::new(
                                format!("Change color of \"{}\"", menu.playlist.name),
                                vec![UndoOp::PlaylistMetaChange {
                                    playlist_id: menu.playlist.id,
                                    before_name: menu.playlist.name.clone(),
                                    after_name: menu.playlist.name.clone(),
                                    before_color: prev_col,
                                    after_color: Some(hex.clone()),
                                }],
                            ));
                            menu.playlist.color_hex = Some(hex);
                            outcome.reload_playlists = true;
                        }
                    }
                    if ui
                        .small_button("Auto Color")
                        .on_hover_text("Reset to automatic playlist color")
                        .clicked()
                    {
                        let prev_col = menu.playlist.color_hex.clone();
                        if db.set_playlist_color(menu.playlist.id, None).is_ok() {
                            outcome.pending_undo_entries.push(UndoEntry::new(
                                format!("Reset color of \"{}\"", menu.playlist.name),
                                vec![UndoOp::PlaylistMetaChange {
                                    playlist_id: menu.playlist.id,
                                    before_name: menu.playlist.name.clone(),
                                    after_name: menu.playlist.name.clone(),
                                    before_color: prev_col,
                                    after_color: None,
                                }],
                            ));
                            menu.playlist.color_hex = None;
                            outcome.reload_playlists = true;
                        }
                    }
                });

                ui.separator();

                if ui.selectable_label(false, "Open Tracks").clicked() {
                    if state.load_playlist(db, &menu.playlist) {
                        config.set_builder_show_playlists = false;
                        outcome.config_changed = true;
                        outcome.reload_playlists = true;
                    }
                    close_menu = true;
                }
                if ui.selectable_label(false, "Rename Playlist…").clicked() {
                    if state.load_playlist(db, &menu.playlist) {
                        config.set_builder_show_playlists = false;
                        state.focus_name_requested = true;
                        outcome.config_changed = true;
                        outcome.reload_playlists = true;
                    }
                    close_menu = true;
                }
                if ui.selectable_label(false, "Duplicate…").clicked() {
                    if state.load_playlist(db, &menu.playlist) {
                        state.save_as_input = next_copy_name(&menu.playlist.name, playlists);
                        state.save_as_open = true;
                    }
                    close_menu = true;
                }
                if menu.playlist.track_count > 0
                    && ui.selectable_label(false, "Export Set Folder…").clicked()
                {
                    if state.load_playlist(db, &menu.playlist) {
                        state.export_move_confirmed = false;
                        state.export_modal_open = true;
                        outcome.reload_playlists = true;
                    }
                    close_menu = true;
                }
                ui.separator();
                if ui
                    .selectable_label(
                        false,
                        RichText::new("Delete Playlist").color(accent_red()),
                    )
                    .clicked()
                {
                    state.confirm_delete_id = Some(menu.playlist.id);
                    close_menu = true;
                }
            });
        });

    if !menu.just_opened
        && ctx.input(|i| i.pointer.any_click())
        && !area_resp.response.contains_pointer()
    {
        close_menu = true;
    }

    if !close_menu {
        menu.just_opened = false;
        state.overview_context_menu = Some(menu);
    }
}

trait SwatchHoverExt {
    fn on_hover_text_pair(self, hex: &str) -> Self;
}

impl SwatchHoverExt for (egui::Rect, egui::Response) {
    fn on_hover_text_pair(self, hex: &str) -> Self {
        let resp = self
            .1
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("Set color {hex}"));
        (self.0, resp)
    }
}

fn render_save_as_modal(
    ctx: &egui::Context,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    state: &mut PlaylistViewState,
    outcome: &mut PlaylistPanelOutcome,
) {
    if !state.save_as_open {
        return;
    }
    let mut keep_open = true;
    egui::Window::new("Duplicate Set As")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.label("Enter a name for the new set copy:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.save_as_input)
                    .hint_text("Friday Peak Set")
                    .desired_width(260.0),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let name_trimmed = state.save_as_input.trim().to_string();
                let duplicate_name = playlists
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(&name_trimmed));
                ui.add_enabled_ui(!name_trimmed.is_empty() && !duplicate_name, |ui| {
                    if ui.button("Create Copy").clicked()
                        || (enter && !name_trimmed.is_empty() && !duplicate_name)
                    {
                        match db.create_playlist(&name_trimmed, &state.draft_track_ids) {
                            Ok(new_id) => {
                                state.active_playlist_id = Some(new_id);
                                state.active_name = name_trimmed.clone();
                                state.name_edit_buf = name_trimmed.clone();
                                state.auto_loaded = true;
                                state.status_banner =
                                    Some(format!("Created set \"{name_trimmed}\""));
                                if let Ok(Some(snap)) = db.get_playlist_snapshot(new_id) {
                                    outcome.pending_undo_entries.push(UndoEntry::new(
                                        format!("Duplicate playlist \"{name_trimmed}\""),
                                        vec![UndoOp::PlaylistLifecycle {
                                            snapshot: snap,
                                            existed_before: false,
                                        }],
                                    ));
                                }
                                state.save_as_open = false;
                                outcome.reload_playlists = true;
                            }
                            Err(err) => {
                                state.status_banner = Some(format!("Duplicate failed: {err}"));
                            }
                        }
                    }
                });
                if duplicate_name {
                    ui.label(
                        RichText::new("Name already exists")
                            .size(11.0)
                            .color(accent_amber()),
                    );
                }
                if ui.button("Cancel").clicked() {
                    state.save_as_open = false;
                }
            });
        });
    if !keep_open {
        state.save_as_open = false;
    }
}

fn render_delete_modal(
    ctx: &egui::Context,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    state: &mut PlaylistViewState,
    outcome: &mut PlaylistPanelOutcome,
) {
    let Some(pid) = state.confirm_delete_id else {
        return;
    };
    let target_name = playlists
        .iter()
        .find(|p| p.id == pid)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| state.active_name.clone());
    let mut keep_open = true;
    egui::Window::new("Delete Playlist")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!("Delete playlist \"{target_name}\" from the database?"))
                    .strong()
                    .color(accent_red()),
            );
            ui.label(
                RichText::new("Audio files in your library folder are not deleted.")
                    .size(11.5)
                    .color(text_muted()),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .button(RichText::new("Delete Playlist").color(accent_red()))
                    .clicked()
                {
                    let snap_opt = db.get_playlist_snapshot(pid).ok().flatten();
                    match db.delete_playlist(pid) {
                        Ok(()) => {
                            if state.active_playlist_id == Some(pid) {
                                state.active_playlist_id = None;
                                state.active_name = "New Set".to_string();
                                state.name_edit_buf = "New Set".to_string();
                                state.draft_track_ids.clear();
                                state.auto_loaded = false;
                            }
                            if let Some(snap) = snap_opt {
                                state.last_deleted_playlist_id = Some(pid);
                                outcome.pending_undo_entries.push(UndoEntry::new(
                                    format!(
                                        "Delete playlist \"{}\" ({} track(s))",
                                        snap.name,
                                        snap.track_ids.len()
                                    ),
                                    vec![UndoOp::PlaylistLifecycle {
                                        snapshot: snap,
                                        existed_before: true,
                                    }],
                                ));
                            }
                            state.status_banner =
                                Some(format!("Deleted \"{target_name}\" (Ctrl+Z to Undo)"));
                            state.confirm_delete_id = None;
                            outcome.reload_playlists = true;
                        }
                        Err(err) => {
                            state.status_banner = Some(format!("Delete failed: {err}"));
                            state.confirm_delete_id = None;
                        }
                    }
                }
                if ui.button("Cancel").clicked() {
                    state.confirm_delete_id = None;
                }
            });
        });
    if !keep_open {
        state.confirm_delete_id = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_export_modal(
    ctx: &egui::Context,
    config: &mut AppConfig,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    draft_tracks: &[TrackRecord],
    is_exporting: bool,
    state: &mut PlaylistViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut PlaylistPanelOutcome,
) {
    if !state.export_modal_open {
        return;
    }
    let mut keep_open = true;

    let default_sets_parent = config.output_dir.as_ref().map(|d| d.join("SETS"));
    let active_parent = state
        .export_custom_dir
        .clone()
        .or_else(|| config.playlist_last_export_dir.clone())
        .or_else(|| default_sets_parent.clone());

    let batch_summaries: Vec<&PlaylistSummary> = state
        .export_batch_playlist_ids
        .as_ref()
        .map(|ids| {
            let id_set: HashSet<i64> = ids.iter().copied().collect();
            playlists
                .iter()
                .filter(|p| id_set.contains(&p.id))
                .collect()
        })
        .unwrap_or_default();
    let is_batch_mode = state.export_batch_playlist_ids.is_some();

    let raw_name = if state.active_name.trim().is_empty() {
        "New Set"
    } else {
        state.active_name.trim()
    };
    let folder_name = sanitize_windows_folder_name(raw_name);
    let modal_title = if is_batch_mode {
        "Export Multiple Playlists to Folder"
    } else {
        "Export Set to Folder"
    };

    egui::Window::new(modal_title)
        .collapsible(false)
        .resizable(false)
        .fixed_size([520.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            let batch_non_empty: Vec<&PlaylistSummary> = batch_summaries
                .iter()
                .copied()
                .filter(|p| p.track_count > 0)
                .collect();
            let batch_empty_count = batch_summaries.len().saturating_sub(batch_non_empty.len());

            if is_batch_mode {
                let total_tracks: usize = batch_non_empty.iter().map(|p| p.track_count).sum();
                let total_secs: f64 = batch_non_empty.iter().map(|p| p.total_duration_secs).sum();
                ui.label(
                    RichText::new(format!(
                        "{} Playlist(s) ({} track(s) • {})",
                        batch_non_empty.len(),
                        total_tracks,
                        format_duration_compact(total_secs)
                    ))
                    .strong()
                    .color(accent_cyan()),
                );
                if batch_empty_count > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{batch_empty_count} empty playlist(s) have 0 tracks and will be skipped."
                        ))
                        .size(11.0)
                        .color(accent_amber()),
                    );
                }
                ui.add_space(4.0);
                ScrollArea::vertical()
                    .id_salt("batch_export_preview_scroll")
                    .max_height(84.0)
                    .show(ui, |ui| {
                        for p in &batch_non_empty {
                            ui.label(
                                RichText::new(format!(
                                    "• {} ({} track(s) • {})",
                                    p.name,
                                    p.track_count,
                                    format_duration_compact(p.total_duration_secs)
                                ))
                                .size(11.5)
                                .color(text_primary()),
                            );
                        }
                    });
            } else {
                let total_bytes: u64 = draft_tracks.iter().map(|t| t.file_size).sum();
                ui.label(
                    RichText::new(format!(
                        "Set \"{folder_name}\" ({} track(s) • {})",
                        draft_tracks.len(),
                        format_bytes(total_bytes)
                    ))
                    .strong()
                    .color(accent_cyan()),
                );
            }
            ui.add_space(6.0);

            // Destination Folder Picker
            egui::Frame::none()
                .fill(bg_elevated())
                .stroke(Stroke::new(1.0_f32, border_subtle()))
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::same(8.0))
                .show(ui, |ui| {
                    ui.label(RichText::new("Destination Folder:").strong().size(12.0));
                    if let Some(ref parent) = active_parent {
                        let target_preview = if is_batch_mode {
                            parent.join("<Playlist Name>")
                        } else {
                            parent.join(&folder_name)
                        };
                        ui.label(
                            RichText::new(target_preview.display().to_string())
                                .monospace()
                                .size(11.5)
                                .color(text_primary()),
                        );
                    } else {
                        ui.label(
                            RichText::new(
                                "No Output Folder set. Click Browse to pick a destination folder.",
                            )
                            .size(11.5)
                            .color(accent_amber()),
                        );
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Browse Destination…").clicked() {
                            if let Some(picked) = rfd::FileDialog::new().pick_folder() {
                                state.export_custom_dir = Some(picked.clone());
                                config.playlist_last_export_dir = Some(picked);
                                outcome.config_changed = true;
                            }
                        }
                        if default_sets_parent.is_some()
                            && ui
                                .button("Default (Output/SETS)")
                                .on_hover_text("Reset destination to <OutputDir>/SETS/<Playlist Name>")
                                .clicked()
                        {
                            state.export_custom_dir = None;
                            config.playlist_last_export_dir = None;
                            outcome.config_changed = true;
                        }
                    });
                });

            ui.add_space(8.0);

            // Mode: Copy vs Move
            ui.label(RichText::new("File Transfer Mode:").strong().size(12.0));
            if ui
                .radio_value(
                    &mut state.export_mode,
                    PlaylistExportMode::Copy,
                    "Copy tracks (Recommended - keeps genre library folders intact)",
                )
                .changed()
            {
                state.export_move_confirmed = false;
            }
            ui.radio_value(
                &mut state.export_mode,
                PlaylistExportMode::Move,
                "Move tracks (Moves originals into the set folder & removes them from genre catalog)",
            );

            if state.export_mode == PlaylistExportMode::Move {
                ui.add_space(4.0);
                egui::Frame::none()
                    .fill(tint_surface(accent_amber(), 0.16))
                    .stroke(Stroke::new(1.0_f32, accent_amber()))
                    .rounding(Rounding::same(6.0))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                "Warning: Moving files takes them out of their genre folders and removes those entries from the library database.",
                            )
                            .size(11.5)
                            .color(accent_amber()),
                        );
                        ui.checkbox(
                            &mut state.export_move_confirmed,
                            "I understand these tracks will be moved out of the genre library",
                        );
                    });
            }

            ui.add_space(8.0);

            // DJ Export Options
            if ui
                .checkbox(
                    &mut config.playlist_export_prefix_numbers,
                    "Prefix filenames in playlist order (01 - Track.mp3, 02 - ...)",
                )
                .changed()
            {
                outcome.config_changed = true;
            }
            if ui
                .checkbox(
                    &mut config.playlist_export_write_m3u8,
                    "Generate .m3u8 playlist file inside folder (Rekordbox / Serato / Traktor)",
                )
                .changed()
            {
                outcome.config_changed = true;
            }
            ui.checkbox(
                &mut state.export_overwrite,
                "Overwrite existing files if destination folder already has them",
            );

            ui.add_space(10.0);

            let has_exportable = if is_batch_mode {
                !batch_non_empty.is_empty()
            } else {
                !draft_tracks.is_empty()
            };
            let can_run = has_exportable
                && active_parent.is_some()
                && !is_exporting
                && (state.export_mode == PlaylistExportMode::Copy || state.export_move_confirmed);

            ui.horizontal(|ui| {
                ui.add_enabled_ui(can_run, |ui| {
                    let run_lbl = if is_batch_mode {
                        format!(
                            "Export {} Set{} Now",
                            batch_non_empty.len(),
                            if batch_non_empty.len() == 1 { "" } else { "s" }
                        )
                    } else {
                        "Export Set Now".to_string()
                    };
                    if ui
                        .button(RichText::new(run_lbl).strong().color(accent_emerald()))
                        .clicked()
                    {
                        if let Some(dest_parent_dir) = active_parent.clone() {
                            if is_batch_mode {
                                let mut items = Vec::with_capacity(batch_non_empty.len());
                                let mut all_ids = HashSet::new();
                                for p in &batch_non_empty {
                                    if let Ok(tracks) = db.get_playlist_tracks(p.id) {
                                        let tids: Vec<i64> =
                                            tracks.into_iter().map(|t| t.id).collect();
                                        all_ids.extend(tids.iter().copied());
                                        items.push(BatchPlaylistExportItem {
                                            playlist_name: p.name.clone(),
                                            track_ids: tids,
                                        });
                                    }
                                }
                                if state.export_mode == PlaylistExportMode::Move {
                                    if let Some(playing_id) = audio.current_track_id() {
                                        if all_ids.contains(&playing_id) {
                                            audio.stop();
                                        }
                                    }
                                }
                                engine.send(EngineCommand::ExportPlaylistsBatch(
                                    BatchPlaylistExportOptions {
                                        playlists: items,
                                        dest_parent_dir,
                                        mode: state.export_mode,
                                        prefix_track_numbers: config.playlist_export_prefix_numbers,
                                        write_m3u8: config.playlist_export_write_m3u8,
                                        overwrite_existing: state.export_overwrite,
                                    },
                                ));
                            } else {
                                if state.export_mode == PlaylistExportMode::Move {
                                    if let Some(playing_id) = audio.current_track_id() {
                                        if state.draft_track_ids.contains(&playing_id) {
                                            audio.stop();
                                        }
                                    }
                                }
                                engine.send(EngineCommand::ExportPlaylist(PlaylistExportOptions {
                                    playlist_name: folder_name.clone(),
                                    track_ids: state.draft_track_ids.clone(),
                                    dest_parent_dir,
                                    mode: state.export_mode,
                                    prefix_track_numbers: config.playlist_export_prefix_numbers,
                                    write_m3u8: config.playlist_export_write_m3u8,
                                    overwrite_existing: state.export_overwrite,
                                }));
                            }
                            state.export_modal_open = false;
                            state.export_batch_playlist_ids = None;
                        }
                    }
                });
                if ui.button("Cancel").clicked() {
                    state.export_modal_open = false;
                    state.export_batch_playlist_ids = None;
                }
            });
        });

    if !keep_open {
        state.export_modal_open = false;
        state.export_batch_playlist_ids = None;
    }
}

fn selected_playlist_track_ids(visible_ids: &[i64], selection: &MultiSelectState) -> Vec<i64> {
    if !selection.checked_ids.is_empty() {
        visible_ids
            .iter()
            .copied()
            .filter(|id| selection.is_checked(*id))
            .collect()
    } else if !selection.highlighted_ids.is_empty() {
        visible_ids
            .iter()
            .copied()
            .filter(|id| selection.is_highlighted(*id))
            .collect()
    } else if let Some(fid) = selection.focused_id() {
        vec![fid]
    } else {
        Vec::new()
    }
}

fn selected_playlist_drag_ids(
    visible_ids: &[i64],
    selection: &MultiSelectState,
    clicked_id: i64,
) -> Vec<i64> {
    if selection.is_checked(clicked_id) && selection.checked_ids.len() > 1 {
        visible_ids
            .iter()
            .copied()
            .filter(|id| selection.is_checked(*id))
            .collect()
    } else if selection.is_highlighted(clicked_id) && selection.highlighted_ids.len() > 1 {
        visible_ids
            .iter()
            .copied()
            .filter(|id| selection.is_highlighted(*id))
            .collect()
    } else {
        vec![clicked_id]
    }
}

fn next_available_set_name(playlists: &[PlaylistSummary]) -> String {
    let base = "New Set";
    if !playlists.iter().any(|p| p.name.eq_ignore_ascii_case(base)) {
        return base.to_string();
    }
    for n in 2..=99 {
        let candidate = format!("New Set {n}");
        if !playlists
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    base.to_string()
}

fn unique_playlist_name_for_save(raw: &str, playlists: &[PlaylistSummary]) -> String {
    let trimmed = raw.trim();
    let base = if trimmed.is_empty() { "New Set" } else { trimmed };
    if !playlists.iter().any(|p| p.name.eq_ignore_ascii_case(base)) {
        return base.to_string();
    }
    for n in 2..=99 {
        let candidate = format!("{base} ({n})");
        if !playlists
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    base.to_string()
}

fn next_copy_name(current: &str, playlists: &[PlaylistSummary]) -> String {
    let trimmed = current.trim();
    let base = if trimmed.is_empty() {
        "New Set Copy".to_string()
    } else {
        format!("{trimmed} (Copy)")
    };
    unique_playlist_name_for_save(&base, playlists)
}

/// Renders a full-width two-column row where the left column (typically an index and
/// wrapping title) claims exact `left_w` width and the right column stays flush-right.
fn render_split_top_row<L, R>(
    ui: &mut Ui,
    actions_w: f32,
    left: impl FnOnce(&mut Ui) -> L,
    right: impl FnOnce(&mut Ui) -> R,
) -> (L, R) {
    let row_w = ui.available_width();
    let gap = 6.0_f32;
    let left_w = (row_w - actions_w - gap).max(60.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let l_out = ui
            .allocate_ui_with_layout(
                Vec2::new(left_w, 19.0),
                egui::Layout::left_to_right(egui::Align::TOP),
                |ui| {
                    ui.set_width(left_w);
                    left(ui)
                },
            )
            .inner;
        let r_out = ui
            .allocate_ui_with_layout(
                Vec2::new(actions_w, 19.0),
                egui::Layout::right_to_left(egui::Align::TOP),
                |ui| {
                    ui.set_width(actions_w);
                    ui.spacing_mut().item_spacing.x = 3.0;
                    right(ui)
                },
            )
            .inner;
        (l_out, r_out)
    })
    .inner
}

fn track_short_label(t: &TrackRecord) -> String {
    match (&t.artist, &t.title) {
        (Some(a), Some(title)) => format!("{a} - {title}"),
        _ => t.file_name.clone(),
    }
}

fn format_duration_compact(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muz_core::{db::NewTrack, TrackStatus};

    fn seed_track_with_meta(
        db: &CatalogDb,
        path: &str,
        bpm: Option<f64>,
        key: Option<&str>,
    ) -> i64 {
        let file_name = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("track.mp3")
            .to_string();
        db.insert_track(&NewTrack {
            file_path: path.to_string(),
            original_path: path.to_string(),
            source_zip: None,
            file_name,
            extension: "mp3".to_string(),
            file_size: 10_000,
            blake3_hash: Some("abc".to_string()),
            genre: "House".to_string(),
            genre_source: "id3".to_string(),
            raw_tag_genre: Some("House".to_string()),
            artist: Some("DJ".to_string()),
            title: Some("Track".to_string()),
            album: None,
            bpm,
            duration_secs: Some(210.0),
            comment: None,
            musical_key: key.map(ToString::to_string),
            file_mtime: None,
            bitrate_kbps: None,
            sample_rate_hz: None,
            audio_fp: None,
            status: TrackStatus::Sorted,
            duplicate_of_path: None,
            dupe_reason: None,
            batch_id: "batch-1".to_string(),
        })
        .unwrap()
    }

    #[test]
    fn playlists_auto_persist_on_add_reorder_remove_rename_color_and_reload() {
        let dir = std::env::temp_dir().join(format!("muzjetter_pl_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = CatalogDb::open(&dir.join("pl.db")).unwrap();
        let t1 = seed_track_with_meta(&db, r"C:\music\one.mp3", Some(124.0), Some("8A"));
        let t2 = seed_track_with_meta(&db, r"C:\music\two.mp3", Some(126.0), Some("9A"));
        let t3 = seed_track_with_meta(&db, r"C:\music\three.mp3", Some(122.0), Some("7A"));

        let mut state = PlaylistViewState::default();
        let existing = db.list_playlists().unwrap();
        assert!(existing.is_empty());

        let (added, skipped) = state.add_tracks_and_persist(&db, &existing, &[t1, t2]);
        assert_eq!((added, skipped), (2, 0));
        assert!(state.active_playlist_id.is_some());
        let pid = state.active_playlist_id.unwrap();

        // Drag reorder via move_item_to persists straight to DB
        assert!(state.move_item_to(0, 2));
        let list_now = db.list_playlists().unwrap();
        state.persist_active_playlist(&db, &list_now);
        assert_eq!(
            db.get_playlist_tracks(pid)
                .unwrap()
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            vec![t2, t1]
        );

        let _ = state.add_tracks_and_persist(&db, &list_now, &[t3]);
        state.remove_item(1);
        state.persist_active_playlist(&db, &list_now);
        assert_eq!(
            db.get_playlist_tracks(pid)
                .unwrap()
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            vec![t2, t3]
        );

        // Custom color persists across DB reload
        db.set_playlist_color(pid, Some("#FB7185")).unwrap();
        let playlists_on_boot = db.list_playlists().unwrap();
        assert_eq!(playlists_on_boot[0].color_hex.as_deref(), Some("#FB7185"));
        assert_eq!(
            playlist_display_color(&playlists_on_boot[0]),
            Color32::from_rgb(0xFB, 0x71, 0x85)
        );

        let mut restarted = PlaylistViewState::default();
        restarted.ensure_loaded_from_db(&db, &playlists_on_boot);
        assert_eq!(restarted.active_playlist_id, Some(pid));
        assert_eq!(restarted.draft_track_ids, vec![t2, t3]);
        assert_eq!(restarted.active_name, restarted.name_edit_buf);

        drop(db);
        drop(restarted);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_builder_side_panel_width_does_not_creep_across_frames() {
        let dir = std::env::temp_dir().join(format!(
            "muzjetter_panel_width_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = CatalogDb::open(&dir.join("lib.db")).unwrap();

        let mut track_ids = Vec::new();
        for idx in 0..18 {
            let id = seed_track_with_meta(
                &db,
                &format!(r"C:\music\track_{idx}.mp3"),
                Some(124.0 + (idx % 12) as f64),
                Some("8A"),
            );
            track_ids.push(id);
        }
        let pid = db.create_playlist("Deep Vinyl Session", &track_ids).unwrap();
        for idx in 1..=15 {
            let _ = db
                .create_playlist(&format!("Crate {idx} Late Night"), &track_ids[..3])
                .unwrap();
        }
        let playlists = db.list_playlists().unwrap();
        let draft_tracks = db.get_playlist_tracks(pid).unwrap();

        let mut state = PlaylistViewState::default();
        state.load_playlist(&db, &playlists[0]);
        let mut config = AppConfig::default();
        let mut audio = AudioPlayer::new(None, 0.5);
        let mut engine = EngineHandle::spawn(config.clone(), db.clone(), || {});

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
            ..Default::default()
        };

        for show_playlists in [false, true] {
            config.set_builder_show_playlists = show_playlists;
            let mut widths = Vec::new();
            for _ in 0..25 {
                let mut panel_w = 0.0_f32;
                let _ = ctx.run(raw_input.clone(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let sp = egui::SidePanel::right("test_playlist_side_panel")
                            .resizable(true)
                            .default_width(340.0)
                            .min_width(240.0)
                            .max_width(832.0)
                            .show_inside(ui, |ui| {
                                let _ = render_playlist_panel(
                                    ui,
                                    &mut config,
                                    &db,
                                    &playlists,
                                    &draft_tracks,
                                    false,
                                    None,
                                    &mut state,
                                    &mut audio,
                                    &engine,
                                );
                            });
                        panel_w = sp.response.rect.width();
                        egui::CentralPanel::default().show_inside(ui, |_ui| {});
                    });
                });
                widths.push(panel_w);
            }
            let first = widths[2];
            let last = *widths.last().unwrap();
            assert!(
                (last - first).abs() < 0.5 && (last - 340.0).abs() < 1.0,
                "SidePanel width drifted when show_playlists={show_playlists}: first={first}, last={last}, widths={widths:?}"
            );
        }

        engine.shutdown(std::time::Duration::from_secs(1));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn drag_reordering_playlists_persists_custom_order_in_db() {
        assert_eq!(compute_playlist_reorder(&[10, 20, 30], 0, 0), None);
        assert_eq!(compute_playlist_reorder(&[10, 20, 30], 0, 1), None);
        assert_eq!(
            compute_playlist_reorder(&[10, 20, 30], 0, 2),
            Some(vec![20, 10, 30])
        );
        assert_eq!(
            compute_playlist_reorder(&[10, 20, 30], 0, 3),
            Some(vec![20, 30, 10])
        );
        assert_eq!(
            compute_playlist_reorder(&[10, 20, 30], 2, 0),
            Some(vec![30, 10, 20])
        );
        assert_eq!(
            compute_playlist_reorder(&[10, 20, 30], 1, 3),
            Some(vec![10, 30, 20])
        );

        let dir = std::env::temp_dir().join(format!(
            "muzjetter_pl_reorder_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("lib.db");
        let db = CatalogDb::open(&db_path).unwrap();

        let t1 = seed_track_with_meta(&db, r"C:\music\t1.mp3", Some(126.0), Some("8A"));
        let p1 = db.create_playlist("Warmup", &[]).unwrap();
        let p2 = db.create_playlist("Peak", &[]).unwrap();
        let p3 = db.create_playlist("Closing", &[]).unwrap();

        let initial_ids: Vec<i64> = db.list_playlists().unwrap().iter().map(|p| p.id).collect();
        assert_eq!(initial_ids, vec![p3, p2, p1]);

        let reordered = compute_playlist_reorder(&initial_ids, 2, 0).unwrap();
        assert_eq!(reordered, vec![p1, p3, p2]);
        db.reorder_playlists(&reordered).unwrap();

        let after_reorder: Vec<i64> = db.list_playlists().unwrap().iter().map(|p| p.id).collect();
        assert_eq!(after_reorder, vec![p1, p3, p2]);

        // Editing a playlist must not reset the custom drag order.
        let _ = db.append_tracks_to_playlist(p2, &[t1]).unwrap();
        let after_edit: Vec<i64> = db.list_playlists().unwrap().iter().map(|p| p.id).collect();
        assert_eq!(after_edit, vec![p1, p3, p2]);

        // Creating a new playlist places it at top while keeping existing custom order.
        let p4 = db.create_playlist("Afterhours", &[]).unwrap();
        drop(db);

        let reopened = CatalogDb::open(&db_path).unwrap();
        let persisted: Vec<i64> = reopened
            .list_playlists()
            .unwrap()
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(persisted, vec![p4, p1, p3, p2]);

        drop(reopened);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn digit_slot_for_key_maps_digits_one_through_zero_to_first_ten_playlists() {
        assert_eq!(digit_slot_for_key(egui::Key::Num1), Some(0));
        assert_eq!(digit_slot_for_key(egui::Key::Num5), Some(4));
        assert_eq!(digit_slot_for_key(egui::Key::Num9), Some(8));
        assert_eq!(digit_slot_for_key(egui::Key::Num0), Some(9));
        assert_eq!(digit_slot_for_key(egui::Key::P), None);
    }

    #[test]
    fn overview_box_click_selects_without_closing_and_double_click_or_name_opens() {
        let dir = std::env::temp_dir().join(format!(
            "muzjetter_overview_click_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = CatalogDb::open(&dir.join("lib.db")).unwrap();
        let t1 = seed_track_with_meta(&db, r"C:\music\a.mp3", Some(125.0), Some("8A"));
        let p1 = db.create_playlist("First Crate", &[t1]).unwrap();
        let p2 = db.create_playlist("Second Crate", &[t1]).unwrap();
        // Second Crate is created last so it sits first; load First Crate initially
        let playlists = db.list_playlists().unwrap();
        let draft_tracks = db.get_playlist_tracks(p1).unwrap();

        let mut state = PlaylistViewState::default();
        let p1_sum = playlists.iter().find(|p| p.id == p1).unwrap();
        state.load_playlist(&db, p1_sum);
        let mut config = AppConfig {
            set_builder_show_playlists: true,
            ..Default::default()
        };
        let mut audio = AudioPlayer::new(None, 0.5);
        let mut engine = EngineHandle::spawn(config.clone(), db.clone(), || {});
        let ctx = egui::Context::default();

        // Warm up 2 frames so box height cache & layout rects settle
        let mut second_card_pos = Pos2::ZERO;
        let run_step = |events: Vec<egui::Event>,
                        time_secs: f64,
                        cfg: &mut AppConfig,
                        st: &mut PlaylistViewState,
                        aud: &mut AudioPlayer|
         -> egui::FullOutput {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                time: Some(time_secs),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::SidePanel::right("overview_click_test_panel")
                        .default_width(340.0)
                        .show_inside(ui, |ui| {
                            let _ = render_playlist_panel(
                                ui,
                                cfg,
                                &db,
                                &playlists,
                                &draft_tracks,
                                false,
                                None,
                                st,
                                aud,
                                &engine,
                            );
                        });
                    egui::CentralPanel::default().show_inside(ui, |_ui| {});
                });
            })
        };

        for f in 0..3 {
            let _ = run_step(Vec::new(), f as f64 * 0.05, &mut config, &mut state, &mut audio);
        }
        let out = run_step(Vec::new(), 0.25, &mut config, &mut state, &mut audio);
        let mut second_name_pos = Pos2::ZERO;
        let mut first_box_bottom_pos = Pos2::ZERO;
        let mut card_index = 0usize;
        for clipped in &out.shapes {
            if let egui::epaint::Shape::Text(ts) = &clipped.shape {
                if ts.galley.text().contains("Second Crate") && second_name_pos == Pos2::ZERO {
                    second_name_pos = egui::pos2(ts.pos.x + 12.0, ts.pos.y + 6.0);
                }
                if ts.galley.text().contains("1 track(s)") {
                    if card_index == 0 {
                        second_card_pos = egui::pos2(ts.pos.x + 20.0, ts.pos.y + 4.0);
                    } else if card_index == 1 {
                        first_box_bottom_pos = egui::pos2(ts.pos.x + 20.0, ts.pos.y + 8.0);
                    }
                    card_index += 1;
                }
            }
        }
        assert_ne!(second_card_pos, Pos2::ZERO);
        assert_ne!(second_name_pos, Pos2::ZERO);
        assert_ne!(first_box_bottom_pos, Pos2::ZERO);

        // Single-click the box's stats row -> selects p2 as active without closing Playlists overview
        for ev in [
            egui::Event::PointerMoved(second_card_pos),
            egui::Event::PointerButton {
                pos: second_card_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: second_card_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ] {
            let _ = run_step(vec![ev], 0.6, &mut config, &mut state, &mut audio);
        }
        let _ = run_step(Vec::new(), 0.65, &mut config, &mut state, &mut audio);
        assert_eq!(state.active_playlist_id, Some(p2));
        assert!(config.set_builder_show_playlists);

        // Double-click the box -> opens Tracks view for p2
        let _ = run_step(
            vec![
                egui::Event::PointerButton {
                    pos: second_card_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: second_card_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            0.70,
            &mut config,
            &mut state,
            &mut audio,
        );
        let _ = run_step(
            vec![
                egui::Event::PointerButton {
                    pos: second_card_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: second_card_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            0.80,
            &mut config,
            &mut state,
            &mut audio,
        );
        assert_eq!(state.active_playlist_id, Some(p2));
        assert!(!config.set_builder_show_playlists);

        // Single-click playlist name -> also opens playlist directly
        config.set_builder_show_playlists = true;
        state.load_playlist(&db, p1_sum);
        for f in 0..2 {
            let _ = run_step(Vec::new(), 1.0 + f as f64 * 0.05, &mut config, &mut state, &mut audio);
        }
        for ev in [
            egui::Event::PointerMoved(second_name_pos),
            egui::Event::PointerButton {
                pos: second_name_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: second_name_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ] {
            let _ = run_step(vec![ev], 1.15, &mut config, &mut state, &mut audio);
        }
        assert_eq!(state.active_playlist_id, Some(p2));
        assert!(!config.set_builder_show_playlists);

        // Whole-box drag from stats row (not title) reorders p2 down past p1 in DB
        config.set_builder_show_playlists = true;
        for f in 0..2 {
            let _ = run_step(Vec::new(), 1.3 + f as f64 * 0.05, &mut config, &mut state, &mut audio);
        }
        let drag_steps = [
            vec![
                egui::Event::PointerMoved(second_card_pos),
                egui::Event::PointerButton {
                    pos: second_card_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerMoved(egui::pos2(
                second_card_pos.x,
                second_card_pos.y + 18.0,
            ))],
            vec![egui::Event::PointerMoved(first_box_bottom_pos)],
            vec![egui::Event::PointerButton {
                pos: first_box_bottom_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ];
        for (i, evs) in drag_steps.into_iter().enumerate() {
            let _ = run_step(evs, 1.5 + i as f64 * 0.05, &mut config, &mut state, &mut audio);
        }
        let reordered_ids: Vec<i64> = db.list_playlists().unwrap().iter().map(|p| p.id).collect();
        assert_eq!(reordered_ids, vec![p1, p2]);

        engine.shutdown(std::time::Duration::from_secs(1));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extra_mouse_buttons_toggle_tracks_and_playlists() {
        let dir = std::env::temp_dir().join(format!(
            "muzjetter_mouse_extra_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = CatalogDb::open(&dir.join("lib.db")).unwrap();
        let t1 = seed_track_with_meta(&db, r"C:\music\m1.mp3", Some(125.0), Some("8A"));
        let p1 = db.create_playlist("Crate A", &[t1]).unwrap();
        let playlists = db.list_playlists().unwrap();
        let draft_tracks = db.get_playlist_tracks(p1).unwrap();

        let mut state = PlaylistViewState::default();
        state.load_playlist(&db, &playlists[0]);
        let mut config = AppConfig::default();
        assert!(!config.set_builder_show_playlists);
        let mut audio = AudioPlayer::new(None, 0.5);
        let mut engine = EngineHandle::spawn(config.clone(), db.clone(), || {});
        let ctx = egui::Context::default();

        let click_extra = |btn: egui::PointerButton,
                           t: f64,
                           cfg: &mut AppConfig,
                           st: &mut PlaylistViewState,
                           aud: &mut AudioPlayer| {
            let pos = egui::pos2(1100.0, 400.0);
            for (dt, evs) in [
                (0.0, vec![egui::Event::PointerMoved(pos)]),
                (
                    0.02,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: btn,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                ),
                (
                    0.04,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: btn,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                ),
            ] {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(1280.0, 800.0),
                        )),
                        time: Some(t + dt),
                        events: evs,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            egui::SidePanel::right("extra_mouse_test_panel")
                                .default_width(340.0)
                                .show_inside(ui, |ui| {
                                    let _ = render_playlist_panel(
                                        ui,
                                        cfg,
                                        &db,
                                        &playlists,
                                        &draft_tracks,
                                        false,
                                        None,
                                        st,
                                        aud,
                                        &engine,
                                    );
                                });
                            egui::CentralPanel::default().show_inside(ui, |_ui| {});
                        });
                    },
                );
            }
        };

        // Back (Extra1) from Tracks -> switches to Playlists
        click_extra(egui::PointerButton::Extra1, 0.1, &mut config, &mut state, &mut audio);
        assert!(config.set_builder_show_playlists);

        // Forward (Extra2) from Playlists -> switches back to Tracks
        click_extra(egui::PointerButton::Extra2, 0.3, &mut config, &mut state, &mut audio);
        assert!(!config.set_builder_show_playlists);

        // Pressing Back (Extra1) or Forward (Extra2) again continues toggling
        click_extra(egui::PointerButton::Extra1, 0.5, &mut config, &mut state, &mut audio);
        assert!(config.set_builder_show_playlists);

        engine.shutdown(std::time::Duration::from_secs(1));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toolbar_bpm_and_clear_wrap_cleanly_at_narrow_width() {
        let dir = std::env::temp_dir().join(format!(
            "muzjetter_toolbar_wrap_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = CatalogDb::open(&dir.join("lib.db")).unwrap();
        let t1 = seed_track_with_meta(&db, r"C:\music\one.mp3", Some(124.0), Some("8A"));
        let t2 = seed_track_with_meta(&db, r"C:\music\two.mp3", Some(128.0), Some("9A"));
        let pid = db.create_playlist("Narrow Bag", &[t1, t2]).unwrap();
        let playlists = db.list_playlists().unwrap();
        let draft_tracks = db.get_playlist_tracks(pid).unwrap();

        let mut state = PlaylistViewState::default();
        state.load_playlist(&db, &playlists[0]);
        let mut config = AppConfig::default();
        let mut audio = AudioPlayer::new(None, 0.5);
        let mut engine = EngineHandle::spawn(config.clone(), db.clone(), || {});
        let ctx = egui::Context::default();

        // Render inside a tight 260px panel (same scenario as screenshot)
        let mut out = egui::FullOutput::default();
        for f in 0..3 {
            out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(1280.0, 800.0),
                    )),
                    time: Some(f as f64 * 0.05),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::SidePanel::right("narrow_toolbar_test_panel")
                            .default_width(260.0)
                            .min_width(240.0)
                            .show_inside(ui, |ui| {
                                let _ = render_playlist_panel(
                                    ui,
                                    &mut config,
                                    &db,
                                    &playlists,
                                    &draft_tracks,
                                    false,
                                    Some("Prev Undo Action"),
                                    &mut state,
                                    &mut audio,
                                    &engine,
                                );
                            });
                        egui::CentralPanel::default().show_inside(ui, |_ui| {});
                    });
                },
            );
        }

        // Verify zero unsupported arrow glyph in BPM button and Clear sits on 1 single line (height < 26px)
        let mut found_bpm = false;
        let mut clear_pos = Pos2::ZERO;
        let mut undo_pos = Pos2::ZERO;
        for clipped in &out.shapes {
            if let egui::epaint::Shape::Text(ts) = &clipped.shape {
                let txt = ts.galley.text();
                assert!(!txt.contains('↑'), "unexpected unsupported glyph in `{txt}`");
                if txt == "BPM" {
                    found_bpm = true;
                }
                if txt == "Clear" {
                    assert!(
                        ts.galley.size().y <= 24.0,
                        "Clear wrapped vertically! height={}",
                        ts.galley.size().y
                    );
                    clear_pos = egui::pos2(ts.pos.x + 8.0, ts.pos.y + 6.0);
                }
                if txt == "Undo" {
                    undo_pos = egui::pos2(ts.pos.x + 8.0, ts.pos.y + 6.0);
                }
            }
        }
        assert!(found_bpm);
        assert_ne!(clear_pos, Pos2::ZERO);
        assert_ne!(undo_pos, Pos2::ZERO);

        // Clicking Clear empties the playlist and emits an UndoEntry
        let mut clear_outcome = PlaylistPanelOutcome::default();
        for ev in [
            egui::Event::PointerMoved(clear_pos),
            egui::Event::PointerButton {
                pos: clear_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: clear_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(1280.0, 800.0),
                    )),
                    time: Some(0.3),
                    events: vec![ev],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::SidePanel::right("narrow_toolbar_test_panel")
                            .default_width(260.0)
                            .min_width(240.0)
                            .show_inside(ui, |ui| {
                                clear_outcome = render_playlist_panel(
                                    ui,
                                    &mut config,
                                    &db,
                                    &playlists,
                                    &draft_tracks,
                                    false,
                                    Some("Prev Undo Action"),
                                    &mut state,
                                    &mut audio,
                                    &engine,
                                );
                            });
                        egui::CentralPanel::default().show_inside(ui, |_ui| {});
                    });
                },
            );
        }
        assert!(state.draft_track_ids.is_empty());
        assert_eq!(clear_outcome.pending_undo_entries.len(), 1);
        assert!(clear_outcome.pending_undo_entries[0]
            .label
            .contains("Clear 2 track(s)"));

        // Re-locate Undo button after Clear added the status banner (panel shifted up cleanly)
        let after_clear_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(1280.0, 800.0),
                )),
                time: Some(0.35),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::SidePanel::right("narrow_toolbar_test_panel")
                        .default_width(260.0)
                        .min_width(240.0)
                        .show_inside(ui, |ui| {
                            let _ = render_playlist_panel(
                                ui,
                                &mut config,
                                &db,
                                &playlists,
                                &draft_tracks,
                                false,
                                Some("Clear 2 track(s)"),
                                &mut state,
                                &mut audio,
                                &engine,
                            );
                        });
                    egui::CentralPanel::default().show_inside(ui, |_ui| {});
                });
            },
        );
        for clipped in &after_clear_out.shapes {
            if let egui::epaint::Shape::Text(ts) = &clipped.shape {
                if ts.galley.text() == "Undo" {
                    undo_pos = egui::pos2(ts.pos.x + 8.0, ts.pos.y + 6.0);
                    break;
                }
            }
        }

        // Clicking inline Undo button triggers outcome.trigger_undo
        let mut undo_clicked_outcome = PlaylistPanelOutcome::default();
        for ev in [
            egui::Event::PointerMoved(undo_pos),
            egui::Event::PointerButton {
                pos: undo_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: undo_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(1280.0, 800.0),
                    )),
                    time: Some(0.45),
                    events: vec![ev],
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::SidePanel::right("narrow_toolbar_test_panel")
                            .default_width(260.0)
                            .min_width(240.0)
                            .show_inside(ui, |ui| {
                                undo_clicked_outcome = render_playlist_panel(
                                    ui,
                                    &mut config,
                                    &db,
                                    &playlists,
                                    &draft_tracks,
                                    false,
                                    Some("Clear 2 track(s)"),
                                    &mut state,
                                    &mut audio,
                                    &engine,
                                );
                            });
                        egui::CentralPanel::default().show_inside(ui, |_ui| {});
                    });
                },
            );
        }
        assert!(undo_clicked_outcome.trigger_undo);

        engine.shutdown(std::time::Duration::from_secs(1));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
