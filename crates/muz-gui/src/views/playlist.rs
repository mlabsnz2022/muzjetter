use std::collections::HashSet;
use std::path::{Path, PathBuf};

use egui::{RichText, ScrollArea, Stroke, Ui};
use muz_core::{
    sanitize_windows_folder_name, AppConfig, CatalogDb, EngineCommand, EngineHandle,
    PlaylistExportMode, PlaylistExportOptions, PlaylistSummary, TrackRecord,
};

use crate::audio::{AudioPlayer, PlaybackQueueItem, PlaybackSource};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_red, best_text_on_fill, bg_elevated,
    bg_surface, border_subtle, format_bytes, full_width_card, list_text_secondary_size,
    list_text_size, status_pill, styled_tab_button, text_muted, text_primary, tint_surface,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::genre_ui::genre_color;

#[derive(Debug, Clone)]
pub struct TrackDragPayload {
    pub track_ids: Vec<i64>,
    pub label: String,
}

pub fn start_track_drag(ctx: &egui::Context, track_ids: Vec<i64>, primary_label: &str) {
    if track_ids.is_empty() {
        return;
    }
    let label = if track_ids.len() == 1 {
        primary_label.to_string()
    } else {
        format!("{} tracks", track_ids.len())
    };
    egui::DragAndDrop::set_payload(ctx, TrackDragPayload { track_ids, label });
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
                .stroke(Stroke::new(1.5_f32, bg_surface()))
                .rounding(egui::Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("🎵 {}", payload.label))
                            .size(12.0)
                            .strong()
                            .color(fg),
                    );
                });
        });
}

pub struct PlaylistViewState {
    pub active_playlist_id: Option<i64>,
    pub active_name: String,
    pub name_edit_buf: String,
    pub focus_name_requested: bool,
    pub draft_track_ids: Vec<i64>,
    pub auto_loaded: bool,
    pub save_as_open: bool,
    pub save_as_input: String,
    pub new_playlist_input: String,
    pub confirm_delete_id: Option<i64>,
    pub export_modal_open: bool,
    pub export_mode: PlaylistExportMode,
    pub export_custom_dir: Option<PathBuf>,
    pub export_overwrite: bool,
    pub export_move_confirmed: bool,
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
            save_as_open: false,
            save_as_input: String::new(),
            new_playlist_input: String::new(),
            confirm_delete_id: None,
            export_modal_open: false,
            export_mode: PlaylistExportMode::Copy,
            export_custom_dir: None,
            export_overwrite: false,
            export_move_confirmed: false,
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

    pub fn remove_item(&mut self, idx: usize) {
        if idx < self.draft_track_ids.len() {
            self.draft_track_ids.remove(idx);
        }
    }

    pub fn clear_items(&mut self) {
        self.draft_track_ids.clear();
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
}

enum TrackListOp {
    MoveUp(usize),
    MoveDown(usize),
    Remove(usize),
}

enum PlaylistOverviewAction {
    OpenTracks(PlaylistSummary),
    OpenExport(PlaylistSummary),
    Delete(i64),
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
        match db.rename_playlist(pid, &target) {
            Ok(()) => {
                state.active_name = target.clone();
                state.name_edit_buf = target.clone();
                state.status_banner = Some(format!("Saved set \"{target}\""));
                outcome.reload_playlists = true;
            }
            Err(err) => {
                state.status_banner = Some(format!("Rename failed: {err}"));
                state.name_edit_buf = state.active_name.clone();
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
                outcome.reload_playlists = true;
            }
            Err(err) => {
                state.status_banner = Some(format!("Create failed: {err}"));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_playlist_panel(
    ui: &mut Ui,
    config: &mut AppConfig,
    db: &CatalogDb,
    playlists: &[PlaylistSummary],
    draft_tracks: &[TrackRecord],
    is_exporting: bool,
    state: &mut PlaylistViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> PlaylistPanelOutcome {
    let mut outcome = PlaylistPanelOutcome::default();

    ui.add_space(4.0);
    // Header row with Tracks | Playlists view switch
    ui.horizontal(|ui| {
        ui.label(RichText::new("🎧").size(15.0).color(accent_cyan()));
        if styled_tab_button(
            ui,
            !config.set_builder_show_playlists,
            "Tracks",
            text_primary(),
        )
        .on_hover_text("View tracks inside the selected set (drop tracks here to add)")
        .clicked()
            && config.set_builder_show_playlists
        {
            config.set_builder_show_playlists = false;
            outcome.config_changed = true;
        }
        let pl_lbl = format!("Playlists ({})", playlists.len());
        if styled_tab_button(
            ui,
            config.set_builder_show_playlists,
            &pl_lbl,
            text_primary(),
        )
        .on_hover_text("View all playlists (drag tracks onto any playlist to add)")
        .clicked()
            && !config.set_builder_show_playlists
        {
            config.set_builder_show_playlists = true;
            outcome.config_changed = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("✕")
                .on_hover_text("Close Set Builder panel")
                .clicked()
            {
                config.playlist_panel_open = false;
                outcome.config_changed = true;
            }
        });
    });

    ui.add_space(4.0);

    if config.set_builder_show_playlists {
        render_playlists_overview(
            ui,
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
        return outcome;
    }

    // Active Playlist Bar (auto-saved on every edit, inline click-to-overwrite Name + Enter)
    full_width_card(ui, |ui| {
        ui.horizontal(|ui| {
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
                .width((ui.available_width() - 4.0).max(120.0))
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    for p in playlists {
                        let label = format!(
                            "{} ({} • {})",
                            p.name,
                            p.track_count,
                            format_duration_compact(p.total_duration_secs)
                        );
                        if ui
                            .selectable_label(state.active_playlist_id == Some(p.id), label)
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
                .desired_width((ui.available_width() - 4.0).max(100.0))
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
                .small_button("+ New")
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
                .small_button("Duplicate…")
                .on_hover_text("Save a copy under a new playlist name")
                .clicked()
            {
                state.save_as_input = next_copy_name(&state.active_name, playlists);
                state.save_as_open = true;
            }

            if let Some(pid) = state.active_playlist_id {
                if ui
                    .small_button(RichText::new("Delete").color(accent_red()))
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
                .color(accent_cyan()),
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

        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(draft_tracks.len() >= 2, |ui| {
                if ui
                    .small_button("Sort BPM (Asc)")
                    .on_hover_text("Sort set tracks from lowest to highest BPM (missing BPM last)")
                    .clicked()
                {
                    state.sort_by_bpm(draft_tracks);
                    state.persist_active_playlist(db, playlists);
                    outcome.reload_playlists = true;
                }
                if ui
                    .small_button("Reverse")
                    .on_hover_text("Reverse track order")
                    .clicked()
                {
                    state.reverse_order();
                    state.persist_active_playlist(db, playlists);
                    outcome.reload_playlists = true;
                }
            });
            ui.add_enabled_ui(!draft_tracks.is_empty(), |ui| {
                if ui
                    .small_button(RichText::new("Clear Set").color(accent_amber()))
                    .clicked()
                {
                    state.clear_items();
                    state.persist_active_playlist(db, playlists);
                    outcome.reload_playlists = true;
                }
            });
            if ui
                .checkbox(&mut config.continuous_autoplay, "Auto-play Next")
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
    render_export_footer(ui, is_exporting, !draft_tracks.is_empty(), state);

    // Track list area fills the remaining height cleanly & acts as a drag-drop target
    let list_height = (ui.available_height() - 28.0).max(90.0);

    let mut pending_op: Option<TrackListOp> = None;
    let prev_playing_id = audio.current_track_id();

    let drag_payload_preview = egui::DragAndDrop::payload::<TrackDragPayload>(ui.ctx());
    let list_card_resp = full_width_card(ui, |ui| {
        if let Some(ref payload) = drag_payload_preview {
            ui.label(
                RichText::new(format!(
                    "+ Drop {} into \"{}\"",
                    payload.label, state.active_name
                ))
                .size(11.5)
                .strong()
                .color(accent_emerald()),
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
                .show(ui, |ui| {
                    let row_font = list_text_size();
                    let sub_font = list_text_secondary_size();
                    let count = draft_tracks.len();
                    let pad_width = if count >= 100 { 3 } else { 2 };
                    let mut prev_bpm: Option<f64> = None;

                    for (idx, t) in draft_tracks.iter().enumerate() {
                        // Consecutive BPM-jump indicator (> 8 BPM delta)
                        if let (Some(pb), Some(cb)) = (prev_bpm, t.bpm) {
                            let delta = cb - pb;
                            if delta.abs() > 8.0 {
                                let sign = if delta > 0.0 { "+" } else { "" };
                                ui.label(
                                    RichText::new(format!("  ⚠ BPM jump {sign}{delta:.0}"))
                                        .size(sub_font)
                                        .color(accent_amber()),
                                );
                            }
                        }
                        prev_bpm = t.bpm;

                        let is_playing = audio.current_track_id() == Some(t.id);
                        let row_fill = if is_playing {
                            tint_surface(accent_emerald(), 0.18)
                        } else if idx % 2 == 1 {
                            bg_elevated()
                        } else {
                            egui::Color32::TRANSPARENT
                        };

                        egui::Frame::none()
                            .fill(row_fill)
                            .rounding(egui::Rounding::same(4.0))
                            .inner_margin(egui::Margin::symmetric(6.0, 4.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("{:0width$}", idx + 1, width = pad_width))
                                            .monospace()
                                            .size(sub_font)
                                            .color(accent_cyan()),
                                    );

                                    let title_str = track_short_label(t);
                                    let title_rt = if is_playing {
                                        RichText::new(format!("🔊 {title_str}"))
                                            .strong()
                                            .size(row_font)
                                            .color(accent_emerald())
                                    } else {
                                        RichText::new(title_str)
                                            .size(row_font)
                                            .color(text_primary())
                                    };
                                    let play_resp = ui
                                        .add(
                                            egui::Label::new(title_rt)
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "Click to {} • {}\nGenre: {}",
                                            if is_playing { "stop" } else { "play preview" },
                                            t.file_path,
                                            t.genre
                                        ));
                                    if play_resp.clicked() {
                                        if is_playing {
                                            audio.stop();
                                        } else {
                                            audio.play_track(
                                                t.id,
                                                Path::new(&t.file_path),
                                                t.duration_secs,
                                                config.needle_drop_preview,
                                            );
                                        }
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 3.0;
                                            if ui
                                                .small_button("✕")
                                                .on_hover_text("Remove from set")
                                                .clicked()
                                            {
                                                pending_op = Some(TrackListOp::Remove(idx));
                                            }
                                            ui.add_enabled_ui(idx + 1 < count, |ui| {
                                                if ui.small_button("▼").on_hover_text("Move down").clicked() {
                                                    pending_op = Some(TrackListOp::MoveDown(idx));
                                                }
                                            });
                                            ui.add_enabled_ui(idx > 0, |ui| {
                                                if ui.small_button("▲").on_hover_text("Move up").clicked() {
                                                    pending_op = Some(TrackListOp::MoveUp(idx));
                                                }
                                            });
                                        },
                                    );
                                });

                                // Secondary compact info line: Genre • BPM • Duration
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
                    }
                });
        }
    });

    if drag_payload_preview.is_some() && pointer_in_rect(ui.ctx(), list_card_resp.response.rect) {
        ui.painter().rect_stroke(
            list_card_resp.response.rect,
            egui::Rounding::same(10.0),
            Stroke::new(2.0_f32, accent_emerald()),
        );
        if ui.ctx().input(|i| i.pointer.any_released()) {
            if let Some(dropped) = egui::DragAndDrop::take_payload::<TrackDragPayload>(ui.ctx()) {
                let (added, skipped) =
                    state.add_tracks_and_persist(db, playlists, &dropped.track_ids);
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
    }

    if let Some(op) = pending_op {
        match op {
            TrackListOp::MoveUp(i) => state.move_item_up(i),
            TrackListOp::MoveDown(i) => state.move_item_down(i),
            TrackListOp::Remove(i) => state.remove_item(i),
        }
        state.persist_active_playlist(db, playlists);
        outcome.reload_playlists = true;
    }

    render_save_as_modal(ui.ctx(), db, playlists, state, &mut outcome);
    render_delete_modal(ui.ctx(), db, playlists, state, &mut outcome);
    render_export_modal(
        ui.ctx(),
        config,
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
            let q = draft_tracks
                .iter()
                .map(|t| {
                    PlaybackQueueItem::new(t.id, PathBuf::from(&t.file_path), t.duration_secs)
                })
                .collect();
            audio.set_playback_queue(PlaybackSource::Playlist, q);
        }
    }

    outcome
}

fn render_export_footer(
    ui: &mut Ui,
    is_exporting: bool,
    has_tracks: bool,
    state: &mut PlaylistViewState,
) {
    egui::TopBottomPanel::bottom("playlist_export_footer")
        .frame(egui::Frame::none())
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            ui.add_space(4.0);
            full_width_card(ui, |ui| {
                ui.horizontal(|ui| {
                    let can_open_export = has_tracks && !is_exporting;
                    ui.add_enabled_ui(can_open_export, |ui| {
                        let btn_text = if is_exporting {
                            "📤 Exporting Set…"
                        } else {
                            "📤 Export Set Folder…"
                        };
                        if ui
                            .button(RichText::new(btn_text).strong().color(accent_emerald()))
                            .on_hover_text(
                                "Copy or move ordered tracks into a SETS folder or USB drive",
                            )
                            .clicked()
                        {
                            state.export_move_confirmed = false;
                            state.export_modal_open = true;
                        }
                    });

                    if let Some(ref exported_dir) = state.last_exported_dir {
                        if exported_dir.exists()
                            && ui
                                .small_button("📁 Open Exported")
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
    state: &mut PlaylistViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut PlaylistPanelOutcome,
) {
    // Quick create bar in Playlists overview
    full_width_card(ui, |ui| {
        ui.horizontal(|ui| {
            let input_w = (ui.available_width() - 36.0).max(110.0);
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
                .add_enabled(
                    !state.new_playlist_input.trim().is_empty(),
                    egui::Button::new("+").small(),
                )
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
                        state.auto_loaded = true;
                        state.status_banner = Some(format!("Created playlist \"{name}\""));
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
            RichText::new("Drag tracks onto any playlist below to add, or click to open its tracks.")
                .size(11.5)
                .color(text_muted()),
        );
    });

    ui.add_space(4.0);
    render_export_footer(ui, is_exporting, !draft_tracks.is_empty(), state);

    let list_height = (ui.available_height() - 28.0).max(90.0);
    let mut pending_action: Option<PlaylistOverviewAction> = None;
    let drag_active = egui::DragAndDrop::payload::<TrackDragPayload>(ui.ctx()).is_some();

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
            ScrollArea::vertical()
                .id_salt("playlist_overview_cards_scroll")
                .max_height(list_height)
                .show(ui, |ui| {
                    let row_font = list_text_size();
                    let sub_font = list_text_secondary_size();
                    let count = playlists.len();
                    let pad_width = if count >= 100 { 3 } else { 2 };

                    for (idx, pl) in playlists.iter().enumerate() {
                        let is_active = state.active_playlist_id == Some(pl.id);
                        let base_fill = if is_active {
                            tint_surface(accent_cyan(), 0.14)
                        } else if idx % 2 == 1 {
                            bg_elevated()
                        } else {
                            egui::Color32::TRANSPARENT
                        };

                        let card_resp = egui::Frame::none()
                            .fill(base_fill)
                            .rounding(egui::Rounding::same(4.0))
                            .inner_margin(egui::Margin::symmetric(6.0, 5.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("{:0width$}", idx + 1, width = pad_width))
                                            .monospace()
                                            .size(sub_font)
                                            .color(accent_cyan()),
                                    );

                                    let name_rt = if is_active {
                                        RichText::new(&pl.name)
                                            .strong()
                                            .size(row_font)
                                            .color(accent_emerald())
                                    } else {
                                        RichText::new(&pl.name)
                                            .strong()
                                            .size(row_font)
                                            .color(text_primary())
                                    };
                                    let click_resp = ui
                                        .add(
                                            egui::Label::new(name_rt)
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "Click to view tracks in \"{}\" (or drag tracks onto this card)",
                                            pl.name
                                        ));
                                    if click_resp.clicked() {
                                        pending_action =
                                            Some(PlaylistOverviewAction::OpenTracks(pl.clone()));
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 3.0;
                                            if ui
                                                .small_button("✕")
                                                .on_hover_text(format!("Delete \"{}\"", pl.name))
                                                .clicked()
                                            {
                                                pending_action =
                                                    Some(PlaylistOverviewAction::Delete(pl.id));
                                            }
                                            if pl.track_count > 0
                                                && ui
                                                    .small_button("📤")
                                                    .on_hover_text(format!(
                                                        "Export \"{}\"",
                                                        pl.name
                                                    ))
                                                    .clicked()
                                            {
                                                pending_action = Some(
                                                    PlaylistOverviewAction::OpenExport(pl.clone()),
                                                );
                                            }
                                            if ui
                                                .small_button("▸")
                                                .on_hover_text("Open tracks")
                                                .clicked()
                                            {
                                                pending_action = Some(
                                                    PlaylistOverviewAction::OpenTracks(pl.clone()),
                                                );
                                            }
                                        },
                                    );
                                });

                                ui.horizontal(|ui| {
                                    ui.add_space(22.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "{} track(s) • {}",
                                            pl.track_count,
                                            format_duration_compact(pl.total_duration_secs)
                                        ))
                                        .monospace()
                                        .size(sub_font)
                                        .color(text_muted()),
                                    );
                                    if is_active {
                                        ui.label(
                                            RichText::new("• Active")
                                                .size(sub_font)
                                                .strong()
                                                .color(accent_cyan()),
                                        );
                                    }
                                });
                            });

                        let card_rect = card_resp.response.rect;
                        if drag_active && pointer_in_rect(ui.ctx(), card_rect) {
                            ui.painter().rect_filled(
                                card_rect,
                                egui::Rounding::same(4.0),
                                tint_surface(accent_emerald(), 0.22),
                            );
                            ui.painter().rect_stroke(
                                card_rect,
                                egui::Rounding::same(4.0),
                                Stroke::new(2.0_f32, accent_emerald()),
                            );
                            if ui.ctx().input(|i| i.pointer.any_released()) {
                                if let Some(dropped) =
                                    egui::DragAndDrop::take_payload::<TrackDragPayload>(ui.ctx())
                                {
                                    match db.append_tracks_to_playlist(pl.id, &dropped.track_ids) {
                                        Ok((added, skipped)) => {
                                            if is_active && added > 0 {
                                                let _ = state.load_playlist(db, pl);
                                            }
                                            let msg = match (added, skipped) {
                                                (0, _) => {
                                                    format!("Track(s) already in \"{}\"", pl.name)
                                                }
                                                (a, 0) => {
                                                    format!("Added {a} track(s) -> \"{}\"", pl.name)
                                                }
                                                (a, s) => format!(
                                                    "Added {a} track(s) -> \"{}\" ({s} already in set)",
                                                    pl.name
                                                ),
                                            };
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
                    }

                    if drag_active {
                        ui.add_space(6.0);
                        let new_drop_resp = egui::Frame::none()
                            .fill(tint_surface(accent_cyan(), 0.08))
                            .stroke(Stroke::new(1.5_f32, accent_cyan()))
                            .rounding(egui::Rounding::same(6.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 10.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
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
                                egui::Rounding::same(6.0),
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
                                            state.auto_loaded = true;
                                            state.status_banner = Some(format!(
                                                "Created \"{name}\" ({} track(s))",
                                                state.draft_track_ids.len()
                                            ));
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
        }
    });

    if let Some(action) = pending_action {
        match action {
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
                    state.export_modal_open = true;
                    outcome.reload_playlists = true;
                }
            }
            PlaylistOverviewAction::Delete(pid) => {
                state.confirm_delete_id = Some(pid);
            }
        }
    }

    render_save_as_modal(ui.ctx(), db, playlists, state, outcome);
    render_delete_modal(ui.ctx(), db, playlists, state, outcome);
    render_export_modal(
        ui.ctx(),
        config,
        draft_tracks,
        is_exporting,
        state,
        audio,
        engine,
        outcome,
    );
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
                    match db.delete_playlist(pid) {
                        Ok(()) => {
                            if state.active_playlist_id == Some(pid) {
                                state.active_playlist_id = None;
                                state.active_name = "New Set".to_string();
                                state.name_edit_buf = "New Set".to_string();
                                state.draft_track_ids.clear();
                                state.auto_loaded = false;
                            }
                            state.status_banner = Some(format!("Deleted \"{target_name}\""));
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

    let raw_name = if state.active_name.trim().is_empty() {
        "New Set"
    } else {
        state.active_name.trim()
    };
    let folder_name = sanitize_windows_folder_name(raw_name);

    egui::Window::new("Export Set to Folder")
        .collapsible(false)
        .resizable(false)
        .fixed_size([520.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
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
            ui.add_space(6.0);

            // Destination Folder Picker
            egui::Frame::none()
                .fill(bg_elevated())
                .stroke(Stroke::new(1.0_f32, border_subtle()))
                .rounding(egui::Rounding::same(6.0))
                .inner_margin(egui::Margin::same(8.0))
                .show(ui, |ui| {
                    ui.label(RichText::new("Destination Folder:").strong().size(12.0));
                    if let Some(ref parent) = active_parent {
                        let full_target = parent.join(&folder_name);
                        ui.label(
                            RichText::new(full_target.display().to_string())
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
                    .rounding(egui::Rounding::same(6.0))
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

            let can_run = !draft_tracks.is_empty()
                && active_parent.is_some()
                && !is_exporting
                && (state.export_mode == PlaylistExportMode::Copy || state.export_move_confirmed);

            ui.horizontal(|ui| {
                ui.add_enabled_ui(can_run, |ui| {
                    if ui
                        .button(RichText::new("📤 Export Set Now").strong().color(accent_emerald()))
                        .clicked()
                    {
                        if let Some(dest_parent_dir) = active_parent.clone() {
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
                            state.export_modal_open = false;
                        }
                    }
                });
                if ui.button("Cancel").clicked() {
                    state.export_modal_open = false;
                }
            });
        });

    if !keep_open {
        state.export_modal_open = false;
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

    fn seed_track(db: &CatalogDb, path: &str) -> i64 {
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
            bpm: Some(124.0),
            duration_secs: Some(210.0),
            comment: None,
            musical_key: None,
            file_mtime: None,
            status: TrackStatus::Sorted,
            duplicate_of_path: None,
            batch_id: "batch-1".to_string(),
        })
        .unwrap()
    }

    #[test]
    fn playlists_auto_persist_on_add_reorder_remove_rename_and_reload() {
        let dir = std::env::temp_dir().join(format!("muzjetter_pl_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = CatalogDb::open(&dir.join("pl.db")).unwrap();
        let t1 = seed_track(&db, r"C:\music\one.mp3");
        let t2 = seed_track(&db, r"C:\music\two.mp3");
        let t3 = seed_track(&db, r"C:\music\three.mp3");

        let mut state = PlaylistViewState::default();
        let existing = db.list_playlists().unwrap();
        assert!(existing.is_empty());

        // Adding tracks auto-creates a saved playlist in SQLite immediately
        let (added, skipped) = state.add_tracks_and_persist(&db, &existing, &[t1, t2, t1]);
        assert_eq!((added, skipped), (2, 1));
        assert!(state.active_playlist_id.is_some());
        let pid = state.active_playlist_id.unwrap();

        let saved_now = db.get_playlist_tracks(pid).unwrap();
        assert_eq!(
            saved_now.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![t1, t2]
        );

        // Reordering and removing persist straight to DB
        state.move_item_down(0);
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

        // Simulated restart: fresh PlaylistViewState restores saved playlist automatically
        let mut restarted = PlaylistViewState::default();
        let playlists_on_boot = db.list_playlists().unwrap();
        restarted.ensure_loaded_from_db(&db, &playlists_on_boot);
        assert_eq!(restarted.active_playlist_id, Some(pid));
        assert_eq!(restarted.draft_track_ids, vec![t2, t3]);
        assert_eq!(restarted.active_name, restarted.name_edit_buf);

        drop(db);
        drop(restarted);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
