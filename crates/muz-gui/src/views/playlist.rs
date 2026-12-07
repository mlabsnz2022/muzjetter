use std::collections::HashSet;
use std::path::{Path, PathBuf};

use egui::{RichText, ScrollArea, Ui};
use muz_core::{
    sanitize_windows_folder_name, AppConfig, CatalogDb, EngineCommand, EngineHandle,
    PlaylistExportMode, PlaylistExportOptions, PlaylistSummary, TrackRecord,
};

use crate::audio::{AudioPlayer, PlaybackQueueItem, PlaybackSource};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_red, bg_elevated, border_subtle,
    format_bytes, full_width_card, list_text_secondary_size, list_text_size, status_pill,
    text_muted, text_primary, tint_surface,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::genre_ui::genre_color;

pub struct PlaylistViewState {
    pub active_playlist_id: Option<i64>,
    pub active_name: String,
    pub draft_track_ids: Vec<i64>,
    pub dirty: bool,
    pub rename_open: bool,
    pub rename_input: String,
    pub save_as_open: bool,
    pub save_as_input: String,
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
            draft_track_ids: Vec::new(),
            dirty: false,
            rename_open: false,
            rename_input: String::new(),
            save_as_open: false,
            save_as_input: String::new(),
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
        if added > 0 {
            self.dirty = true;
        }
        (added, skipped)
    }

    pub fn move_item_up(&mut self, idx: usize) {
        if idx > 0 && idx < self.draft_track_ids.len() {
            self.draft_track_ids.swap(idx, idx - 1);
            self.dirty = true;
        }
    }

    pub fn move_item_down(&mut self, idx: usize) {
        if idx + 1 < self.draft_track_ids.len() {
            self.draft_track_ids.swap(idx, idx + 1);
            self.dirty = true;
        }
    }

    pub fn remove_item(&mut self, idx: usize) {
        if idx < self.draft_track_ids.len() {
            self.draft_track_ids.remove(idx);
            self.dirty = true;
        }
    }

    pub fn clear_items(&mut self) {
        if !self.draft_track_ids.is_empty() {
            self.draft_track_ids.clear();
            self.dirty = true;
        }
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
            self.dirty = true;
        }
    }

    pub fn reverse_order(&mut self) {
        if self.draft_track_ids.len() >= 2 {
            self.draft_track_ids.reverse();
            self.dirty = true;
        }
    }

    pub fn reset_for_library_switch(&mut self) {
        self.active_playlist_id = None;
        self.active_name = "New Set".to_string();
        self.draft_track_ids.clear();
        self.dirty = false;
        self.rename_open = false;
        self.save_as_open = false;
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
    // Header row
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("🎧 Set Builder")
                .strong()
                .size(15.0)
                .color(accent_cyan()),
        );
        if state.dirty {
            status_pill(ui, "unsaved", accent_amber());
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

    // Load / Save Bar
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
                format!("(Unsaved: {})", state.active_name)
            };

            egui::ComboBox::from_id_salt("playlist_selector_combo")
                .width((ui.available_width() - 4.0).max(120.0))
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(state.active_playlist_id.is_none(), "(New Unsaved Set)")
                        .clicked()
                    {
                        state.active_playlist_id = None;
                        state.active_name = "New Set".to_string();
                        state.draft_track_ids.clear();
                        state.dirty = false;
                        state.status_banner = None;
                        outcome.reload_playlists = true;
                    }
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
                        {
                            match db.get_playlist_tracks(p.id) {
                                Ok(loaded) => {
                                    state.active_playlist_id = Some(p.id);
                                    state.active_name = p.name.clone();
                                    state.draft_track_ids = loaded.iter().map(|t| t.id).collect();
                                    state.dirty = false;
                                    state.status_banner = Some(format!(
                                        "Loaded \"{}\" ({} track(s))",
                                        p.name,
                                        state.draft_track_ids.len()
                                    ));
                                    outcome.reload_playlists = true;
                                }
                                Err(err) => {
                                    state.status_banner =
                                        Some(format!("Failed loading set: {err}"));
                                }
                            }
                        }
                    }
                });
        });

        ui.add_space(4.0);

        if state.active_playlist_id.is_none() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name:").size(12.0).color(text_muted()));
                ui.add(
                    egui::TextEdit::singleline(&mut state.active_name)
                        .hint_text("Playlist / Set name…")
                        .desired_width((ui.available_width() - 4.0).max(100.0)),
                );
            });
            ui.add_space(4.0);
        }

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
            if ui
                .small_button("New")
                .on_hover_text("Start a fresh empty set")
                .clicked()
            {
                state.active_playlist_id = None;
                state.active_name = next_available_set_name(playlists);
                state.draft_track_ids.clear();
                state.dirty = false;
                state.status_banner = None;
                outcome.reload_playlists = true;
            }

            let save_lbl = if state.active_playlist_id.is_some() {
                "💾 Save"
            } else {
                "💾 Save Set"
            };
            if ui
                .small_button(RichText::new(save_lbl).color(accent_emerald()))
                .clicked()
            {
                if let Some(pid) = state.active_playlist_id {
                    match db.save_playlist_items(pid, &state.draft_track_ids) {
                        Ok(()) => {
                            state.dirty = false;
                            state.status_banner =
                                Some(format!("Saved \"{}\"", state.active_name));
                            outcome.reload_playlists = true;
                        }
                        Err(err) => {
                            state.status_banner = Some(format!("Save failed: {err}"));
                        }
                    }
                } else {
                    let candidate_name = unique_playlist_name_for_save(&state.active_name, playlists);
                    match db.create_playlist(&candidate_name, &state.draft_track_ids) {
                        Ok(new_id) => {
                            state.active_playlist_id = Some(new_id);
                            state.active_name = candidate_name.clone();
                            state.dirty = false;
                            state.status_banner = Some(format!("Created set \"{candidate_name}\""));
                            outcome.reload_playlists = true;
                        }
                        Err(err) => {
                            state.status_banner = Some(format!("Save failed: {err}"));
                        }
                    }
                }
            }

            if ui
                .small_button("Save As…")
                .on_hover_text("Save a copy under a new set name")
                .clicked()
            {
                state.save_as_input = next_copy_name(&state.active_name, playlists);
                state.save_as_open = true;
            }

            if let Some(pid) = state.active_playlist_id {
                if ui.small_button("Rename").clicked() {
                    state.rename_input = state.active_name.clone();
                    state.rename_open = true;
                }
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
                    outcome.reload_playlists = true;
                }
                if ui
                    .small_button("Reverse")
                    .on_hover_text("Reverse track order")
                    .clicked()
                {
                    state.reverse_order();
                    outcome.reload_playlists = true;
                }
            });
            ui.add_enabled_ui(!draft_tracks.is_empty(), |ui| {
                if ui
                    .small_button(RichText::new("Clear Set").color(accent_amber()))
                    .clicked()
                {
                    state.clear_items();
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
    egui::TopBottomPanel::bottom("playlist_export_footer")
        .frame(egui::Frame::none())
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            ui.add_space(4.0);
            full_width_card(ui, |ui| {
                ui.horizontal(|ui| {
                    let can_open_export = !draft_tracks.is_empty() && !is_exporting;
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

    // Track list area fills the remaining height cleanly
    let list_height = (ui.available_height() - 28.0).max(90.0);

    let mut pending_op: Option<TrackListOp> = None;
    let prev_playing_id = audio.current_track_id();

    full_width_card(ui, |ui| {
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
                        "Select tracks in Library or Sound Map and click '+ Add to Set', right-click -> Add to Set, or press P.",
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

    if let Some(op) = pending_op {
        match op {
            TrackListOp::MoveUp(i) => state.move_item_up(i),
            TrackListOp::MoveDown(i) => state.move_item_down(i),
            TrackListOp::Remove(i) => state.remove_item(i),
        }
        outcome.reload_playlists = true;
    }

    render_save_as_modal(ui.ctx(), db, playlists, state, &mut outcome);
    render_rename_modal(ui.ctx(), db, state, &mut outcome);
    render_delete_modal(ui.ctx(), db, state, &mut outcome);
    render_export_modal(ui.ctx(), config, draft_tracks, is_exporting, state, audio, engine, &mut outcome);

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
    egui::Window::new("Save Set As")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.label("Enter a name for the saved set:");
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
                    if ui.button("Save Set").clicked() || (enter && !name_trimmed.is_empty() && !duplicate_name) {
                        match db.create_playlist(&name_trimmed, &state.draft_track_ids) {
                            Ok(new_id) => {
                                state.active_playlist_id = Some(new_id);
                                state.active_name = name_trimmed.clone();
                                state.dirty = false;
                                state.status_banner = Some(format!("Saved new set \"{name_trimmed}\""));
                                state.save_as_open = false;
                                outcome.reload_playlists = true;
                            }
                            Err(err) => {
                                state.status_banner = Some(format!("Save As failed: {err}"));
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

fn render_rename_modal(
    ctx: &egui::Context,
    db: &CatalogDb,
    state: &mut PlaylistViewState,
    outcome: &mut PlaylistPanelOutcome,
) {
    if !state.rename_open {
        return;
    }
    let Some(pid) = state.active_playlist_id else {
        state.rename_open = false;
        return;
    };
    let mut keep_open = true;
    egui::Window::new("Rename Set")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.label("New playlist name:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.rename_input).desired_width(260.0),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let trimmed = state.rename_input.trim().to_string();
                ui.add_enabled_ui(!trimmed.is_empty(), |ui| {
                    if ui.button("Rename").clicked() || (enter && !trimmed.is_empty()) {
                        match db.rename_playlist(pid, &trimmed) {
                            Ok(()) => {
                                state.active_name = trimmed.clone();
                                state.status_banner = Some(format!("Renamed set to \"{trimmed}\""));
                                state.rename_open = false;
                                outcome.reload_playlists = true;
                            }
                            Err(err) => {
                                state.status_banner = Some(format!("Rename failed: {err}"));
                            }
                        }
                    }
                });
                if ui.button("Cancel").clicked() {
                    state.rename_open = false;
                }
            });
        });
    if !keep_open {
        state.rename_open = false;
    }
}

fn render_delete_modal(
    ctx: &egui::Context,
    db: &CatalogDb,
    state: &mut PlaylistViewState,
    outcome: &mut PlaylistPanelOutcome,
) {
    let Some(pid) = state.confirm_delete_id else {
        return;
    };
    let mut keep_open = true;
    egui::Window::new("Delete Saved Set")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!(
                    "Delete saved set \"{}\" from the database?",
                    state.active_name
                ))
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
                    .button(RichText::new("Delete Set").color(accent_red()))
                    .clicked()
                {
                    match db.delete_playlist(pid) {
                        Ok(()) => {
                            state.active_playlist_id = None;
                            state.active_name = "New Set".to_string();
                            state.draft_track_ids.clear();
                            state.dirty = false;
                            state.status_banner = Some("Deleted saved set".to_string());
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
                .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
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
                            RichText::new("No Output Folder set. Click Browse to pick a destination folder.")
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
                    .stroke(egui::Stroke::new(1.0_f32, accent_amber()))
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
