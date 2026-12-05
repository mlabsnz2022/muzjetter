use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;

use egui::{RichText, ScrollArea, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    AiVerdict, AppConfig, EngineCommand, EngineHandle, GenreCount, GenreEngine, TrackFilter,
    TrackRecord, TrackStatus,
};

use crate::audio::AudioPlayer;
use crate::theme::{
    card_frame, format_bytes, status_pill, styled_tab_button, ACCENT_AMBER, ACCENT_CYAN,
    ACCENT_EMERALD, ACCENT_PURPLE, ACCENT_RED, BG_ELEVATED, BG_SURFACE, BORDER_SUBTLE, TEXT_MUTED,
    TEXT_ON_ACCENT, TEXT_PRIMARY,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::genre_ui::genre_color;
use crate::views::selection::MultiSelectState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Genre,
    Source,
    Size,
    Status,
}

#[derive(Default, Clone, Copy)]
pub struct LibraryRenderOutcome {
    pub query_changed: bool,
    pub config_changed: bool,
}

pub struct TrackContextMenu {
    pub pos: egui::Pos2,
    pub target_ids: Vec<i64>,
    pub primary_track_id: i64,
    pub primary_label: String,
    pub primary_path: String,
    pub primary_duration: Option<f64>,
    pub genre_input: String,
    pub highlighted_idx: usize,
    pub just_opened: bool,
}

#[derive(Default)]
pub struct LibraryViewState {
    pub filter: TrackFilter,
    pub search: String,
    pub genre_filters: BTreeSet<String>,
    pub exclude_genre_filters: bool,
    pub sort_col: Option<SortColumn>,
    pub sort_asc: bool,
    pub selection: MultiSelectState,
    pub pending_scroll_row: Option<usize>,
    pub focus_search_requested: bool,
    pub show_shortcuts_help: bool,
    pub more_genres_open: bool,
    pub more_genres_search: String,
    pub context_menu: Option<TrackContextMenu>,
    pub confirm_permanent_ids: Option<Vec<i64>>,
    pub assign_target_track_ids: Vec<i64>,
    pub assign_genre_input: String,
    pub assign_just_opened: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn render_library(
    ui: &mut Ui,
    config: &mut AppConfig,
    tracks: &[TrackRecord],
    library_genres: &[GenreCount],
    ai_badges: &HashMap<i64, (AiVerdict, f32)>,
    is_rescanning_db: bool,
    state: &mut LibraryViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> LibraryRenderOutcome {
    let mut outcome = LibraryRenderOutcome::default();

    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            for (label, f) in [
                ("All", TrackFilter::All),
                ("Sorted", TrackFilter::Sorted),
                ("UNKNOWN", TrackFilter::Unknown),
                ("DUPES", TrackFilter::Dupe),
            ] {
                if styled_tab_button(ui, state.filter == f, label, TEXT_PRIMARY).clicked() {
                    state.filter = f;
                    outcome.query_changed = true;
                }
            }

            ui.separator();

            ui.label(RichText::new("Search:").color(TEXT_MUTED));
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.search)
                    .hint_text("Filename, artist, title, genre…  (/ or Ctrl+F)")
                    .desired_width(210.0),
            );
            if state.focus_search_requested {
                resp.request_focus();
                state.focus_search_requested = false;
            }
            if resp.changed() {
                outcome.query_changed = true;
            }
            if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                resp.surrender_focus();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!is_rescanning_db, |ui| {
                    let btn_label = if is_rescanning_db {
                        "↻ Rescanning…"
                    } else {
                        "↻ Rescan DB"
                    };
                    if ui
                        .button(RichText::new(btn_label).color(ACCENT_CYAN))
                        .on_hover_text(
                            "Verify all database track references on disk, remove missing files, and index any new files in the output folder",
                        )
                        .clicked()
                    {
                        engine.send(EngineCommand::RescanDatabase);
                    }
                });
                ui.label(
                    RichText::new(format!("Showing {} track(s)", tracks.len()))
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
                if config.hide_loops_in_library {
                    status_pill(ui, "LOOPS hidden (Settings)", ACCENT_AMBER);
                }
            });
        });

        // Quick Multi-Select Colored Genre Pill Bar
        let quick_pills = build_quick_genre_pills(config, library_genres, 8);
        if !quick_pills.is_empty() || !state.genre_filters.is_empty() {
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                ui.label(
                    RichText::new("Genres:")
                        .size(11.5)
                        .color(TEXT_MUTED),
                );

                for pill_genre in &quick_pills {
                    let active = state.genre_filters.contains(pill_genre);
                    let col = genre_color(pill_genre);
                    let count_opt = library_genres
                        .iter()
                        .find(|gc| gc.genre.eq_ignore_ascii_case(pill_genre))
                        .map(|gc| gc.count);
                    let label = match count_opt {
                        Some(n) => format!("{pill_genre} ({n})"),
                        None => pill_genre.clone(),
                    };
                    let btn = if active {
                        egui::Button::new(
                            RichText::new(&label)
                                .size(11.5)
                                .strong()
                                .color(TEXT_ON_ACCENT),
                        )
                        .fill(col)
                        .stroke(egui::Stroke::new(1.0_f32, col))
                        .rounding(egui::Rounding::same(12.0))
                    } else {
                        egui::Button::new(RichText::new(&label).size(11.5).color(col))
                            .fill(egui::Color32::from_rgba_unmultiplied(
                                col.r(),
                                col.g(),
                                col.b(),
                                22,
                            ))
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(
                                    col.r(),
                                    col.g(),
                                    col.b(),
                                    135,
                                ),
                            ))
                            .rounding(egui::Rounding::same(12.0))
                    };
                    let pill_resp = ui
                        .add(btn)
                        .on_hover_text("Click to toggle genre filter • Right-click to solo / pin");
                    if pill_resp.clicked() {
                        if active {
                            state.genre_filters.remove(pill_genre);
                        } else {
                            state.genre_filters.insert(pill_genre.clone());
                        }
                        outcome.query_changed = true;
                    }
                    pill_resp.context_menu(|ui| {
                        if ui.button(format!("🎯 Solo \"{pill_genre}\"")).clicked() {
                            state.genre_filters.clear();
                            state.genre_filters.insert(pill_genre.clone());
                            state.exclude_genre_filters = false;
                            outcome.query_changed = true;
                            ui.close_menu();
                        }
                        let is_pinned = config
                            .pinned_genre_pills
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(pill_genre));
                        let pin_lbl = if is_pinned {
                            "📌 Unpin Pill"
                        } else {
                            "📌 Pin Pill First"
                        };
                        if ui.button(pin_lbl).clicked() {
                            if is_pinned {
                                config
                                    .pinned_genre_pills
                                    .retain(|p| !p.eq_ignore_ascii_case(pill_genre));
                            } else {
                                config.pinned_genre_pills.push(pill_genre.clone());
                            }
                            outcome.config_changed = true;
                            ui.close_menu();
                        }
                        if let Some(ref out) = config.output_dir {
                            let folder = out.join(pill_genre);
                            if ui.button("📁 Open Genre Folder").clicked() {
                                open_in_explorer(&folder);
                                ui.close_menu();
                            }
                        }
                    });
                }

                // Show any active extra genres that aren't in the first 8 pills
                let extra_active: Vec<String> = state
                    .genre_filters
                    .iter()
                    .filter(|g| !quick_pills.iter().any(|q| q.eq_ignore_ascii_case(g)))
                    .cloned()
                    .collect();
                for extra_g in extra_active {
                    let col = genre_color(&extra_g);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(format!("{extra_g} ✕"))
                                    .size(11.5)
                                    .strong()
                                    .color(TEXT_ON_ACCENT),
                            )
                            .fill(col)
                            .rounding(egui::Rounding::same(12.0)),
                        )
                        .clicked()
                    {
                        state.genre_filters.remove(&extra_g);
                        outcome.query_changed = true;
                    }
                }

                if ui
                    .small_button("+ More…")
                    .on_hover_text("Pick from all genres in library")
                    .clicked()
                {
                    state.more_genres_open = !state.more_genres_open;
                }

                if !state.genre_filters.is_empty() {
                    let excl_btn = if state.exclude_genre_filters {
                        egui::Button::new(
                            RichText::new("Exclude: ON")
                                .size(11.5)
                                .strong()
                                .color(TEXT_ON_ACCENT),
                        )
                        .fill(ACCENT_AMBER)
                        .rounding(egui::Rounding::same(10.0))
                    } else {
                        egui::Button::new(
                            RichText::new("Exclude").size(11.5).color(TEXT_MUTED),
                        )
                        .fill(BG_ELEVATED)
                        .rounding(egui::Rounding::same(10.0))
                    };
                    if ui
                        .add(excl_btn)
                        .on_hover_text("Invert filter: show tracks NOT in the highlighted genres")
                        .clicked()
                    {
                        state.exclude_genre_filters = !state.exclude_genre_filters;
                        outcome.query_changed = true;
                    }
                }

                if (!state.genre_filters.is_empty() || !state.search.trim().is_empty())
                    && ui
                        .small_button(RichText::new("✕ Clear Filters").color(ACCENT_RED))
                        .clicked()
                {
                    state.genre_filters.clear();
                    state.exclude_genre_filters = false;
                    state.search.clear();
                    outcome.query_changed = true;
                }
            });
        }
    });

    ui.add_space(6.0);

    if tracks.is_empty() {
        state.selection.retain_visible(&[]);
        card_frame().show(ui, |ui| {
            ui.label(RichText::new("No tracks match the current filter.").color(TEXT_MUTED));
        });
        render_more_genres_window(ui.ctx(), config, library_genres, state, &mut outcome);
        return outcome;
    }

    let mut sorted_tracks: Vec<&TrackRecord> = tracks.iter().collect();
    if let Some(col) = state.sort_col {
        let asc = state.sort_asc;
        sorted_tracks.sort_by(|a, b| {
            let ord = match col {
                SortColumn::Name => {
                    track_display_label(a)
                        .to_lowercase()
                        .cmp(&track_display_label(b).to_lowercase())
                }
                SortColumn::Genre => a.genre.to_lowercase().cmp(&b.genre.to_lowercase()),
                SortColumn::Source => {
                    a.genre_source
                        .to_lowercase()
                        .cmp(&b.genre_source.to_lowercase())
                }
                SortColumn::Size => a.file_size.cmp(&b.file_size),
                SortColumn::Status => status_rank(a.status).cmp(&status_rank(b.status)),
            };
            let primary = if asc { ord } else { ord.reverse() };
            primary.then_with(|| a.id.cmp(&b.id))
        });
    }

    let sorted_ids: Vec<i64> = sorted_tracks.iter().map(|t| t.id).collect();
    state.selection.retain_visible(&sorted_ids);

    // DJ Keyboard Controls (active when no text box, modal, or context menu has focus)
    let modal_open = state.confirm_permanent_ids.is_some()
        || !state.assign_target_track_ids.is_empty()
        || state.more_genres_open
        || state.context_menu.is_some();
    if !ui.ctx().wants_keyboard_input() && !modal_open {
        let (shift, ctrl) =
            ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));

        // 1. Focus navigation: Up / W (-1), Down / S (+1), PageUp / PageDown, Home / End
        let nav_step: Option<(usize, i64)> = if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::S)
        }) {
            state.selection.step_focus(&sorted_ids, 1, shift)
        } else if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::W)
        }) {
            state.selection.step_focus(&sorted_ids, -1, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::PageDown)) {
            state.selection.step_focus(&sorted_ids, 12, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::PageUp)) {
            state.selection.step_focus(&sorted_ids, -12, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::Home)) {
            state.selection.jump_focus(&sorted_ids, false, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::End)) {
            state.selection.jump_focus(&sorted_ids, true, shift)
        } else {
            None
        };

        if let Some((idx, track_id)) = nav_step {
            state.pending_scroll_row = Some(idx);
            if config.auto_play_on_nav && !shift {
                if let Some(t) = sorted_tracks.get(idx) {
                    audio.play_track(
                        track_id,
                        Path::new(&t.file_path),
                        t.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        // 2. Space: Play / Pause focused track
        if ui.input(|i| i.key_pressed(egui::Key::Space)) {
            let target_id = state
                .selection
                .focused_id()
                .or_else(|| sorted_ids.first().copied());
            if let Some(tid) = target_id {
                if audio.current_track_id() == Some(tid) {
                    audio.toggle_pause();
                } else if let Some((idx, t)) =
                    sorted_tracks.iter().enumerate().find(|(_, tr)| tr.id == tid)
                {
                    state.selection.step_focus(&sorted_ids, 0, false);
                    if state.selection.focused_id().is_none() {
                        state.selection.handle_row_click(&sorted_ids, tid, false, false);
                    }
                    state.pending_scroll_row = Some(idx);
                    audio.play_track(
                        tid,
                        Path::new(&t.file_path),
                        t.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        // 3. Enter: Play next track (Shift+Enter: previous track)
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let delta = if shift { -1 } else { 1 };
            if let Some((idx, tid)) = state.selection.step_focus(&sorted_ids, delta, false) {
                state.pending_scroll_row = Some(idx);
                if let Some(t) = sorted_tracks.get(idx) {
                    audio.play_track(
                        tid,
                        Path::new(&t.file_path),
                        t.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        // 4. Seek & Transport: Left/A (-10s / -30s), Right/D (+10s / +30s), 0-9 needle drop, M mute
        let big_jump = if shift { 30.0 } else { 10.0 };
        if ui.input(|i| i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::D)) {
            audio.seek_relative(big_jump);
        }
        if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::A)) {
            audio.seek_relative(-big_jump);
        }
        for (key, frac) in [
            (egui::Key::Num0, 0.0),
            (egui::Key::Num1, 0.1),
            (egui::Key::Num2, 0.2),
            (egui::Key::Num3, 0.3),
            (egui::Key::Num4, 0.4),
            (egui::Key::Num5, 0.5),
            (egui::Key::Num6, 0.6),
            (egui::Key::Num7, 0.7),
            (egui::Key::Num8, 0.8),
            (egui::Key::Num9, 0.9),
        ] {
            if ui.input(|i| i.key_pressed(key)) {
                audio.seek_fraction(frac);
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::M)) {
            audio.toggle_mute();
        }

        // 5. Curation & Search: X checkbox, G Assign Genre, Delete recycle, Ctrl+F / Slash search, Ctrl+A select all, Esc clear
        if ui.input(|i| i.key_pressed(egui::Key::X)) {
            state.selection.toggle_highlighted_checked();
        }
        if ctrl && ui.input(|i| i.key_pressed(egui::Key::A)) {
            state.selection.select_all_checked(&sorted_ids);
        }
        if (ctrl && ui.input(|i| i.key_pressed(egui::Key::F)))
            || (!shift && ui.input(|i| i.key_pressed(egui::Key::Slash)))
        {
            state.focus_search_requested = true;
        }
        if shift && ui.input(|i| i.key_pressed(egui::Key::Slash)) {
            state.show_shortcuts_help = !state.show_shortcuts_help;
        }
        if ui.input(|i| i.key_pressed(egui::Key::G)) {
            let targets: Vec<i64> = if !state.selection.checked_ids.is_empty() {
                state.selection.checked_ids.iter().copied().collect()
            } else if !state.selection.highlighted_ids.is_empty() {
                state.selection.highlighted_ids.iter().copied().collect()
            } else if let Some(fid) = state.selection.focused_id() {
                vec![fid]
            } else {
                Vec::new()
            };
            if !targets.is_empty() {
                let first_genre = targets
                    .first()
                    .and_then(|id| sorted_tracks.iter().find(|t| t.id == *id))
                    .map(|t| t.genre.as_str())
                    .filter(|g| *g != "UNKNOWN" && *g != "DUPES")
                    .unwrap_or("");
                state.assign_genre_input = first_genre.to_string();
                state.assign_target_track_ids = targets;
                state.assign_just_opened = true;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
            let targets: Vec<i64> = if !state.selection.checked_ids.is_empty() {
                state.selection.checked_ids.iter().copied().collect()
            } else if !state.selection.highlighted_ids.is_empty() {
                state.selection.highlighted_ids.iter().copied().collect()
            } else if let Some(fid) = state.selection.focused_id() {
                vec![fid]
            } else {
                Vec::new()
            };
            if !targets.is_empty() {
                if let Some(playing_id) = audio.current_track_id() {
                    if targets.contains(&playing_id) {
                        audio.stop();
                    }
                }
                engine.send(EngineCommand::DeleteTracks {
                    ids: targets.clone(),
                    permanent: false,
                });
                for id in &targets {
                    state.selection.checked_ids.remove(id);
                }
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.selection.clear_highlight();
        }
    }

    // Multi-select, Audition Controls & Bulk Action Bar
    let selected_bytes: u64 = sorted_tracks
        .iter()
        .filter(|t| state.selection.is_checked(t.id))
        .map(|t| t.file_size)
        .sum();
    let selected_vec: Vec<i64> = state.selection.checked_ids.iter().copied().collect();
    let any_selected = !selected_vec.is_empty();

    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Select All").clicked() {
                state.selection.select_all_checked(&sorted_ids);
            }
            if ui.button("Select None").clicked() {
                state.selection.clear_checked();
            }

            ui.separator();

            ui.label(
                RichText::new(format!(
                    "{} selected • {}",
                    selected_vec.len(),
                    format_bytes(selected_bytes)
                ))
                .strong()
                .color(ACCENT_CYAN),
            );
            if !state.selection.highlighted_ids.is_empty() {
                status_pill(
                    ui,
                    &format!("{} highlighted", state.selection.highlighted_ids.len()),
                    TEXT_MUTED,
                );
            }

            ui.separator();

            if ui
                .checkbox(&mut config.auto_play_on_nav, "Auto-play ↑↓/WS")
                .on_hover_text("Automatically start playing when stepping rows with Up/Down or W/S")
                .changed()
            {
                outcome.config_changed = true;
            }
            if ui
                .checkbox(&mut config.needle_drop_preview, "Needle-drop 25%")
                .on_hover_text("Jump 25% into tracks (>20s) on keyboard playback to preview drops faster")
                .changed()
            {
                outcome.config_changed = true;
            }
            if ui
                .small_button("⌨ Shortcuts")
                .on_hover_text("Show DJ keyboard shortcuts (?)")
                .clicked()
            {
                state.show_shortcuts_help = !state.show_shortcuts_help;
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(any_selected, |ui| {
                    if ui
                        .button(RichText::new("Delete Permanently…").color(ACCENT_RED))
                        .clicked()
                    {
                        state.confirm_permanent_ids = Some(selected_vec.clone());
                    }

                    if ui
                        .button(
                            RichText::new("Move Selected to Recycle Bin")
                                .strong()
                                .color(ACCENT_AMBER),
                        )
                        .clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if state.selection.is_checked(playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::DeleteTracks {
                            ids: selected_vec.clone(),
                            permanent: false,
                        });
                        state.selection.clear_checked();
                    }

                    if ui
                        .button(
                            RichText::new("Assign Genre…")
                                .strong()
                                .color(ACCENT_CYAN),
                        )
                        .on_hover_text("Move all selected tracks into a genre folder (G)")
                        .clicked()
                    {
                        state.assign_target_track_ids = selected_vec.clone();
                        state.assign_just_opened = true;
                        let first_genre = selected_vec
                            .first()
                            .and_then(|id| tracks.iter().find(|t| t.id == *id))
                            .map(|t| t.genre.as_str())
                            .filter(|g| *g != "UNKNOWN" && *g != "DUPES")
                            .unwrap_or("");
                        state.assign_genre_input = first_genre.to_string();
                    }
                });
            });
        });
    });

    ui.add_space(6.0);

    let all_selected =
        !sorted_ids.is_empty() && sorted_ids.iter().all(|id| state.selection.is_checked(*id));
    let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
    let pointer_pos = ui.ctx().pointer_interact_pos().unwrap_or(egui::Pos2::ZERO);

    card_frame().show(ui, |ui| {
        let mut table = TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .sense(egui::Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(28.0))
            .column(Column::remainder().at_least(380.0))
            .column(Column::initial(115.0).at_least(80.0))
            .column(Column::initial(90.0).at_least(70.0))
            .column(Column::initial(75.0).at_least(60.0))
            .column(Column::initial(145.0).at_least(95.0))
            .column(Column::initial(135.0).at_least(120.0));
        if let Some(scroll_idx) = state.pending_scroll_row.take() {
            table = table.scroll_to_row(scroll_idx, None);
        }
        table
            .header(24.0, |mut header| {
                header.col(|ui| {
                    let mut hdr_checked = all_selected;
                    if ui.checkbox(&mut hdr_checked, "").changed() {
                        if hdr_checked {
                            state.selection.select_all_checked(&sorted_ids);
                        } else {
                            state.selection.clear_checked();
                        }
                    }
                });
                header.col(|ui| {
                    sort_header_btn(
                        ui,
                        state,
                        SortColumn::Name,
                        "Track / Filename (click to play / stop)",
                    );
                });
                header.col(|ui| {
                    sort_header_btn(ui, state, SortColumn::Genre, "Genre");
                });
                header.col(|ui| {
                    sort_header_btn(ui, state, SortColumn::Source, "Source");
                });
                header.col(|ui| {
                    sort_header_btn(ui, state, SortColumn::Size, "Size");
                });
                header.col(|ui| {
                    sort_header_btn(ui, state, SortColumn::Status, "Status");
                });
                header.col(|ui| {
                    ui.strong("Actions");
                });
            })
            .body(|body| {
                body.rows(28.0, sorted_tracks.len(), |mut row| {
                    let t = sorted_tracks[row.index()];
                    let is_playing_row = audio.current_track_id() == Some(t.id);
                    row.set_selected(state.selection.is_highlighted(t.id));
                    let mut row_click_handled = false;

                    row.col(|ui| {
                        let mut checked = state.selection.is_checked(t.id);
                        if ui.checkbox(&mut checked, "").changed() {
                            state
                                .selection
                                .handle_checkbox_toggle(&sorted_ids, t.id, checked, shift);
                            row_click_handled = true;
                        }
                    });

                    let mut label_secondary = false;
                    row.col(|ui| {
                        let label = track_display_label(t);

                        ui.horizontal(|ui| {
                            let track_text = if is_playing_row {
                                RichText::new(format!("🔊 {label}"))
                                    .strong()
                                    .color(ACCENT_EMERALD)
                            } else {
                                RichText::new(&label).color(TEXT_PRIMARY)
                            };

                            let resp = ui
                                .add(egui::Label::new(track_text).sense(egui::Sense::click()))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if is_playing_row {
                                    format!(
                                        "Click to stop • Shift/Ctrl+click to select • Right-click for menu • {}",
                                        t.file_path
                                    )
                                } else {
                                    format!(
                                        "Click to play • Shift/Ctrl+click to select • Right-click for menu • {}",
                                        t.file_path
                                    )
                                });

                            if resp.clicked() {
                                if shift || ctrl {
                                    state
                                        .selection
                                        .handle_row_click(&sorted_ids, t.id, shift, ctrl);
                                } else {
                                    if audio.current_track_id() == Some(t.id) {
                                        audio.stop();
                                    } else {
                                        audio.play_track(
                                            t.id,
                                            Path::new(&t.file_path),
                                            t.duration_secs,
                                            config.needle_drop_preview,
                                        );
                                    }
                                    state
                                        .selection
                                        .handle_row_click(&sorted_ids, t.id, false, false);
                                }
                                row_click_handled = true;
                            }
                            if resp.secondary_clicked() {
                                label_secondary = true;
                            }

                            if is_playing_row {
                                ui.add_space(6.0);
                                let pause_icon = if audio.is_paused() { "▶" } else { "||" };
                                if ui
                                    .small_button(pause_icon)
                                    .on_hover_text(if audio.is_paused() { "Resume" } else { "Pause" })
                                    .clicked()
                                {
                                    audio.toggle_pause();
                                    row_click_handled = true;
                                }

                                let total_secs = audio.total_duration().as_secs_f64().max(0.1);
                                let mut pos_secs = audio.position().as_secs_f64().clamp(0.0, total_secs);

                                ui.push_id(t.id, |ui| {
                                    ui.style_mut().spacing.slider_width = 180.0;
                                    let slider = ui.add(
                                        egui::Slider::new(&mut pos_secs, 0.0..=total_secs)
                                            .show_value(false),
                                    );
                                    if slider.changed() {
                                        audio.seek(Duration::from_secs_f64(pos_secs));
                                    }
                                    if slider.clicked() || slider.dragged() {
                                        row_click_handled = true;
                                    }
                                });

                                ui.label(
                                    RichText::new(format!(
                                        "{} / {}",
                                        format_mm_ss(pos_secs),
                                        format_mm_ss(total_secs)
                                    ))
                                    .monospace()
                                    .size(11.0)
                                    .color(ACCENT_CYAN),
                                );

                                if !audio.is_paused() {
                                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                                }
                            }
                        });
                    });

                    row.col(|ui| {
                        let gcol = genre_color(&t.genre);
                        ui.label(RichText::new(&t.genre).strong().color(gcol));
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(&t.genre_source).size(11.5).color(TEXT_MUTED));
                    });
                    row.col(|ui| {
                        ui.label(format_bytes(t.file_size));
                    });
                    row.col(|ui| {
                        let (lbl, col) = match t.status {
                            TrackStatus::Sorted => ("Sorted", ACCENT_EMERALD),
                            TrackStatus::Unknown => ("UNKNOWN", ACCENT_AMBER),
                            TrackStatus::Dupe => ("DUPES", ACCENT_PURPLE),
                        };
                        status_pill(ui, lbl, col);
                        if let Some(&(verdict, prob)) = ai_badges.get(&t.id) {
                            let (ai_lbl, ai_col) = match verdict {
                                AiVerdict::LikelyAi => {
                                    (format!("AI {:.0}%", prob * 100.0), ACCENT_RED)
                                }
                                AiVerdict::Uncertain => {
                                    (format!("AI? {:.0}%", prob * 100.0), ACCENT_AMBER)
                                }
                                AiVerdict::LikelyHuman => ("Human".to_string(), TEXT_MUTED),
                            };
                            ui.add_space(4.0);
                            status_pill(ui, &ai_lbl, ai_col);
                        }
                    });
                    row.col(|ui| {
                        if t.status != TrackStatus::Dupe
                            && ui.small_button("Assign Genre").clicked()
                        {
                            state.assign_target_track_ids = vec![t.id];
                            state.assign_just_opened = true;
                            state.assign_genre_input = if t.genre == "UNKNOWN" {
                                String::new()
                            } else {
                                t.genre.clone()
                            };
                            row_click_handled = true;
                        }
                        if let Some(parent) = Path::new(&t.file_path).parent() {
                            if ui.small_button("📁").on_hover_text("Open folder").clicked() {
                                open_in_explorer(parent);
                                row_click_handled = true;
                            }
                        }
                    });

                    let row_resp = row.response();
                    if !row_click_handled && row_resp.clicked() {
                        state
                            .selection
                            .handle_row_click(&sorted_ids, t.id, shift, ctrl);
                    }
                    if label_secondary || row_resp.secondary_clicked() {
                        let target_ids = if state.selection.is_checked(t.id)
                            && state.selection.checked_ids.len() > 1
                        {
                            state.selection.checked_ids.iter().copied().collect()
                        } else if state.selection.is_highlighted(t.id)
                            && state.selection.highlighted_ids.len() > 1
                        {
                            state.selection.highlighted_ids.iter().copied().collect()
                        } else {
                            state
                                .selection
                                .handle_row_click(&sorted_ids, t.id, false, false);
                            vec![t.id]
                        };
                        state.context_menu = Some(TrackContextMenu {
                            pos: pointer_pos,
                            target_ids,
                            primary_track_id: t.id,
                            primary_label: track_display_label(t),
                            primary_path: t.file_path.clone(),
                            primary_duration: t.duration_secs,
                            genre_input: String::new(),
                            highlighted_idx: 0,
                            just_opened: true,
                        });
                    }
                });
            });
    });

    // Confirmation modal for Permanent Track Deletion
    if let Some(ids) = state.confirm_permanent_ids.clone() {
        egui::Window::new("Confirm Permanent Track Deletion")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new(format!(
                        "Are you sure you want to PERMANENTLY delete {} track(s)?",
                        ids.len()
                    ))
                    .strong()
                    .color(ACCENT_RED),
                );
                ui.label(
                    RichText::new("This removes the audio files from disk (bypassing the Recycle Bin) and cannot be undone.")
                        .color(TEXT_MUTED),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Yes, Delete Permanently").color(ACCENT_RED))
                        .clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::DeleteTracks {
                            ids: ids.clone(),
                            permanent: true,
                        });
                        for id in &ids {
                            state.selection.checked_ids.remove(id);
                        }
                        state.confirm_permanent_ids = None;
                    }
                    if ui.button("Cancel").clicked() {
                        state.confirm_permanent_ids = None;
                    }
                });
            });
    }

    // Inline modal to manually assign a genre (supports single or multiple selected tracks)
    if !state.assign_target_track_ids.is_empty() {
        let target_ids = state.assign_target_track_ids.clone();
        let target_count = target_ids.len();
        let move_btn_label = if target_count == 1 {
            "Move Track".to_string()
        } else {
            format!("Move {target_count} Tracks")
        };

        let all_genres = collect_all_genres(&config.genre_aliases, library_genres);
        let needle = state.assign_genre_input.trim().to_lowercase();
        let filtered = filter_genres_by_query(&all_genres, &[], &needle);
        let exact_match = !needle.is_empty()
            && filtered
                .iter()
                .any(|g| g.eq_ignore_ascii_case(state.assign_genre_input.trim()));

        egui::Window::new("Assign Genre Folder")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.set_min_width(280.0);
                if target_count == 1 {
                    ui.label("Enter or pick a destination genre folder:");
                } else {
                    ui.label(
                        RichText::new(format!(
                            "Enter or pick a destination genre folder for {target_count} selected tracks:"
                        ))
                        .strong()
                        .color(ACCENT_CYAN),
                    );
                }

                let input_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.assign_genre_input)
                        .hint_text("Type to search genres (e.g. Melodic Techno)…")
                        .desired_width(280.0),
                );
                if state.assign_just_opened {
                    input_resp.request_focus();
                    state.assign_just_opened = false;
                }

                let submitted_enter = input_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !state.assign_genre_input.trim().is_empty();

                // Live auto-populated genre suggestions dropdown
                egui::Frame::none()
                    .fill(BG_ELEVATED)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::same(6.0))
                    .show(ui, |ui| {
                        ui.set_min_width(268.0);
                        if filtered.is_empty() {
                            ui.label(
                                RichText::new(format!(
                                    "No known genre matches '{}' - will create new folder",
                                    state.assign_genre_input.trim()
                                ))
                                .size(11.5)
                                .color(ACCENT_AMBER),
                            );
                        } else {
                            ScrollArea::vertical()
                                .id_salt("assign_genre_autocomplete_scroll")
                                .max_height(160.0)
                                .show(ui, |ui| {
                                    for g in &filtered {
                                        let is_exact = state
                                            .assign_genre_input
                                            .trim()
                                            .eq_ignore_ascii_case(g);
                                        if ui
                                            .selectable_label(is_exact, RichText::new(g).size(12.5))
                                            .clicked()
                                        {
                                            state.assign_genre_input = g.clone();
                                        }
                                    }
                                });
                            if !needle.is_empty() && !exact_match {
                                ui.separator();
                                ui.label(
                                    RichText::new(format!(
                                        "Or press {move_btn_label} to create new folder '{}'",
                                        state.assign_genre_input.trim()
                                    ))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                                );
                            }
                        }
                    });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let can_apply = !state.assign_genre_input.trim().is_empty();
                    let clicked_apply = ui
                        .add_enabled(can_apply, egui::Button::new(&move_btn_label))
                        .clicked();
                    if can_apply && (clicked_apply || submitted_enter) {
                        let chosen = state.assign_genre_input.trim().to_string();
                        apply_genre_reassignment(
                            &target_ids,
                            &chosen,
                            config,
                            audio,
                            engine,
                            &mut state.selection.checked_ids,
                        );
                        outcome.config_changed = true;
                        state.assign_target_track_ids.clear();
                    }
                    if ui.button("Cancel").clicked() {
                        state.assign_target_track_ids.clear();
                    }
                });
            });
    }

    render_more_genres_window(ui.ctx(), config, library_genres, state, &mut outcome);
    render_shortcuts_window(ui.ctx(), state);
    render_track_context_menu(ui.ctx(), config, library_genres, state, audio, engine, &mut outcome);

    outcome
}

fn build_quick_genre_pills(
    config: &AppConfig,
    library_genres: &[GenreCount],
    max_pills: usize,
) -> Vec<String> {
    let mut pills: Vec<String> = Vec::new();
    for pinned in &config.pinned_genre_pills {
        let trimmed = pinned.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("UNKNOWN")
            || trimmed.eq_ignore_ascii_case("DUPES")
        {
            continue;
        }
        if !pills.iter().any(|p| p.eq_ignore_ascii_case(trimmed)) {
            pills.push(trimmed.to_string());
        }
        if pills.len() >= max_pills {
            return pills;
        }
    }
    for gc in library_genres {
        if gc.genre.is_empty()
            || gc.genre.eq_ignore_ascii_case("UNKNOWN")
            || gc.genre.eq_ignore_ascii_case("DUPES")
        {
            continue;
        }
        if !pills.iter().any(|p| p.eq_ignore_ascii_case(&gc.genre)) {
            pills.push(gc.genre.clone());
        }
        if pills.len() >= max_pills {
            break;
        }
    }
    pills
}

fn collect_all_genres(
    genre_aliases: &std::collections::BTreeMap<String, String>,
    library_genres: &[GenreCount],
) -> BTreeSet<String> {
    let genre_engine = GenreEngine::new(genre_aliases);
    let mut all_genres: BTreeSet<String> = genre_engine.known_genres().into_iter().collect();
    for g in library_genres {
        if !g.genre.is_empty() && g.genre != "UNKNOWN" && g.genre != "DUPES" {
            all_genres.insert(g.genre.clone());
        }
    }
    all_genres
}

fn filter_genres_by_query(
    all_genres: &BTreeSet<String>,
    recent_genres: &[String],
    needle_lower: &str,
) -> Vec<String> {
    let mut matched: Vec<String> = all_genres
        .iter()
        .filter(|g| needle_lower.is_empty() || g.to_lowercase().contains(needle_lower))
        .cloned()
        .collect();
    matched.sort_by(|a, b| {
        let a_prefix = !needle_lower.is_empty() && a.to_lowercase().starts_with(needle_lower);
        let b_prefix = !needle_lower.is_empty() && b.to_lowercase().starts_with(needle_lower);
        b_prefix
            .cmp(&a_prefix)
            .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
    });

    if needle_lower.is_empty() && !recent_genres.is_empty() {
        let mut ordered = Vec::with_capacity(recent_genres.len() + matched.len());
        for rg in recent_genres {
            if !ordered.iter().any(|x: &String| x.eq_ignore_ascii_case(rg)) {
                ordered.push(rg.clone());
            }
        }
        for g in matched {
            if !ordered.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
                ordered.push(g);
            }
        }
        return ordered;
    }

    matched
}

fn apply_genre_reassignment(
    target_ids: &[i64],
    chosen_genre: &str,
    config: &mut AppConfig,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    checked_ids: &mut BTreeSet<i64>,
) {
    let trimmed = chosen_genre.trim();
    if trimmed.is_empty() || target_ids.is_empty() {
        return;
    }
    if let Some(playing_id) = audio.current_track_id() {
        if target_ids.contains(&playing_id) {
            audio.stop();
        }
    }
    engine.send(EngineCommand::ReassignTracksGenre {
        track_ids: target_ids.to_vec(),
        new_genre: trimmed.to_string(),
    });
    config.record_recent_genre(trimmed);
    for id in target_ids {
        checked_ids.remove(id);
    }
}

fn render_more_genres_window(
    ctx: &egui::Context,
    config: &mut AppConfig,
    library_genres: &[GenreCount],
    state: &mut LibraryViewState,
    outcome: &mut LibraryRenderOutcome,
) {
    if !state.more_genres_open {
        return;
    }
    let mut keep_open = true;
    egui::Window::new("All Library Genres")
        .collapsible(false)
        .resizable(true)
        .default_size([320.0, 420.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.more_genres_search)
                        .hint_text("Search genres…")
                        .desired_width(200.0),
                );
                if !state.genre_filters.is_empty()
                    && ui.small_button("Clear All").clicked()
                {
                    state.genre_filters.clear();
                    state.exclude_genre_filters = false;
                    outcome.query_changed = true;
                }
            });
            ui.add_space(4.0);
            let q = state.more_genres_search.trim().to_ascii_lowercase();
            ScrollArea::vertical()
                .id_salt("more_genres_picker_scroll")
                .max_height(320.0)
                .show(ui, |ui| {
                    for gc in library_genres {
                        if !q.is_empty() && !gc.genre.to_ascii_lowercase().contains(&q) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            let mut checked = state.genre_filters.contains(&gc.genre);
                            if ui
                                .checkbox(&mut checked, format!("{} ({})", gc.genre, gc.count))
                                .changed()
                            {
                                if checked {
                                    state.genre_filters.insert(gc.genre.clone());
                                } else {
                                    state.genre_filters.remove(&gc.genre);
                                }
                                outcome.query_changed = true;
                            }
                            let is_pinned = config
                                .pinned_genre_pills
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(&gc.genre));
                            if ui
                                .small_button(if is_pinned { "📌" } else { "Pin" })
                                .on_hover_text("Pin or unpin genre pill in LIBRARY")
                                .clicked()
                            {
                                if is_pinned {
                                    config
                                        .pinned_genre_pills
                                        .retain(|p| !p.eq_ignore_ascii_case(&gc.genre));
                                } else {
                                    config.pinned_genre_pills.push(gc.genre.clone());
                                }
                                outcome.config_changed = true;
                            }
                        });
                    }
                });
        });
    state.more_genres_open = keep_open;
}

fn render_shortcuts_window(ctx: &egui::Context, state: &mut LibraryViewState) {
    if !state.show_shortcuts_help {
        return;
    }
    let mut keep_open = true;
    egui::Window::new("DJ Keyboard Shortcuts")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            let rows = [
                ("Up / Down or W / S", "Move row focus (+ Shift extends selection)"),
                ("PageUp / PageDown / Home / End", "Jump fast across list"),
                ("Space", "Play / Pause focused track"),
                ("Enter / Shift+Enter", "Play next / previous track"),
                ("Left / Right or A / D", "Seek -10s / +10s (+ Shift: 30s)"),
                ("0 .. 9", "Jump to 0% .. 90% of current track"),
                ("M", "Mute / Unmute preview audio"),
                ("X", "Tick / untick checkboxes for highlighted rows"),
                ("G", "Assign Genre to selected / focused tracks"),
                ("Delete", "Move selected / focused tracks to Recycle Bin"),
                ("Ctrl+F or /", "Focus search box"),
                ("Ctrl+A / Esc", "Tick all visible / Clear row highlight"),
                ("Right-Click row", "Live type-to-filter genre menu & actions"),
            ];
            egui::Grid::new("dj_shortcuts_grid")
                .num_columns(2)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    for (k, desc) in rows {
                        ui.label(RichText::new(k).monospace().strong().color(ACCENT_CYAN));
                        ui.label(RichText::new(desc).color(TEXT_PRIMARY));
                        ui.end_row();
                    }
                });
        });
    state.show_shortcuts_help = keep_open;
}

#[allow(clippy::too_many_arguments)]
fn render_track_context_menu(
    ctx: &egui::Context,
    config: &mut AppConfig,
    library_genres: &[GenreCount],
    state: &mut LibraryViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut LibraryRenderOutcome,
) {
    let Some(mut menu) = state.context_menu.take() else {
        return;
    };

    let all_genres = collect_all_genres(&config.genre_aliases, library_genres);
    let needle = menu.genre_input.trim().to_lowercase();
    let filtered = filter_genres_by_query(&all_genres, &config.recent_assigned_genres, &needle);

    if !filtered.is_empty() {
        menu.highlighted_idx = menu.highlighted_idx.min(filtered.len() - 1);
    } else {
        menu.highlighted_idx = 0;
    }

    let mut close_menu = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close_menu = true;
    }

    let area_resp = egui::Area::new(egui::Id::new("library_track_context_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(menu.pos)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(BG_SURFACE)
                .stroke(egui::Stroke::new(1.5_f32, ACCENT_CYAN))
                .rounding(egui::Rounding::same(8.0))
                .inner_margin(egui::Margin::same(10.0))
                .shadow(egui::epaint::Shadow {
                    offset: egui::vec2(0.0, 6.0),
                    blur: 14.0,
                    spread: 0.0,
                    color: egui::Color32::from_black_alpha(150),
                })
                .show(ui, |ui| {
                    ui.set_width(270.0);
                    let header_lbl = if menu.target_ids.len() == 1 {
                        menu.primary_label.clone()
                    } else {
                        format!("{} selected tracks", menu.target_ids.len())
                    };
                    ui.label(RichText::new(header_lbl).strong().size(12.5).color(ACCENT_CYAN));
                    ui.add_space(4.0);

                    let filter_resp = ui.add(
                        egui::TextEdit::singleline(&mut menu.genre_input)
                            .hint_text("Move to genre… (type to filter)")
                            .desired_width(250.0),
                    );
                    if menu.just_opened {
                        filter_resp.request_focus();
                    }

                    if !filtered.is_empty() {
                        if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                            menu.highlighted_idx = (menu.highlighted_idx + 1).min(filtered.len() - 1);
                        }
                        if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                            menu.highlighted_idx = menu.highlighted_idx.saturating_sub(1);
                        }
                    }

                    let pressed_enter = ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && (filter_resp.has_focus() || filter_resp.lost_focus());
                    if pressed_enter {
                        let chosen = if let Some(g) = filtered.get(menu.highlighted_idx) {
                            Some(g.clone())
                        } else if !menu.genre_input.trim().is_empty() {
                            Some(menu.genre_input.trim().to_string())
                        } else {
                            None
                        };
                        if let Some(chosen_genre) = chosen {
                            apply_genre_reassignment(
                                &menu.target_ids,
                                &chosen_genre,
                                config,
                                audio,
                                engine,
                                &mut state.selection.checked_ids,
                            );
                            outcome.config_changed = true;
                            close_menu = true;
                        }
                    }

                    ui.add_space(3.0);
                    egui::Frame::none()
                        .fill(BG_ELEVATED)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(egui::Rounding::same(6.0))
                        .inner_margin(egui::Margin::same(4.0))
                        .show(ui, |ui| {
                            ui.set_min_width(248.0);
                            if filtered.is_empty() {
                                let custom = menu.genre_input.trim();
                                if custom.is_empty() {
                                    ui.label(RichText::new("No genres available").color(TEXT_MUTED));
                                } else if ui
                                    .button(
                                        RichText::new(format!("+ Create & Move to '{custom}'"))
                                            .strong()
                                            .color(ACCENT_EMERALD),
                                    )
                                    .clicked()
                                {
                                    apply_genre_reassignment(
                                        &menu.target_ids,
                                        custom,
                                        config,
                                        audio,
                                        engine,
                                        &mut state.selection.checked_ids,
                                    );
                                    outcome.config_changed = true;
                                    close_menu = true;
                                }
                            } else {
                                ScrollArea::vertical()
                                    .id_salt("context_menu_genre_scroll")
                                    .max_height(185.0)
                                    .show(ui, |ui| {
                                        for (idx, g) in filtered.iter().enumerate() {
                                            let is_recent = needle.is_empty()
                                                && config
                                                    .recent_assigned_genres
                                                    .iter()
                                                    .any(|r| r.eq_ignore_ascii_case(g));
                                            let label = if is_recent {
                                                format!("★ {g}")
                                            } else {
                                                g.clone()
                                            };
                                            let selected = idx == menu.highlighted_idx;
                                            let col = genre_color(g);
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    RichText::new(label).size(12.0).color(col),
                                                )
                                                .clicked()
                                            {
                                                apply_genre_reassignment(
                                                    &menu.target_ids,
                                                    g,
                                                    config,
                                                    audio,
                                                    engine,
                                                    &mut state.selection.checked_ids,
                                                );
                                                outcome.config_changed = true;
                                                close_menu = true;
                                            }
                                        }
                                    });
                            }
                        });

                    ui.separator();

                    let is_playing = audio.current_track_id() == Some(menu.primary_track_id);
                    let play_lbl = if is_playing {
                        "⏹ Stop Preview"
                    } else {
                        "▶ Play Preview"
                    };
                    if ui.selectable_label(false, play_lbl).clicked() {
                        if is_playing {
                            audio.stop();
                        } else {
                            audio.play_track(
                                menu.primary_track_id,
                                Path::new(&menu.primary_path),
                                menu.primary_duration,
                                config.needle_drop_preview,
                            );
                        }
                        close_menu = true;
                    }
                    if let Some(parent) = Path::new(&menu.primary_path).parent() {
                        if ui.selectable_label(false, "📁 Show in Explorer").clicked() {
                            open_in_explorer(parent);
                            close_menu = true;
                        }
                    }
                    if ui.selectable_label(false, "📋 Copy File Path").clicked() {
                        ctx.copy_text(menu.primary_path.clone());
                        close_menu = true;
                    }
                    if config.output_dir.is_some()
                        && ui
                            .selectable_label(
                                false,
                                RichText::new("🤖 Move to AI_GENERATED").color(ACCENT_PURPLE),
                            )
                            .clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if menu.target_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::MoveTracksToAiFolder {
                            track_ids: menu.target_ids.clone(),
                        });
                        for id in &menu.target_ids {
                            state.selection.checked_ids.remove(id);
                        }
                        close_menu = true;
                    }
                    if ui
                        .selectable_label(
                            false,
                            RichText::new("🗑 Move to Recycle Bin").color(ACCENT_AMBER),
                        )
                        .clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if menu.target_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::DeleteTracks {
                            ids: menu.target_ids.clone(),
                            permanent: false,
                        });
                        for id in &menu.target_ids {
                            state.selection.checked_ids.remove(id);
                        }
                        close_menu = true;
                    }
                    if ui
                        .selectable_label(
                            false,
                            RichText::new("Delete Permanently…").color(ACCENT_RED),
                        )
                        .clicked()
                    {
                        state.confirm_permanent_ids = Some(menu.target_ids.clone());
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
        state.context_menu = Some(menu);
    }
}

fn sort_header_btn(
    ui: &mut Ui,
    state: &mut LibraryViewState,
    col: SortColumn,
    label: &str,
) {
    let active = state.sort_col == Some(col);
    let arrow = if active {
        if state.sort_asc {
            " ↑"
        } else {
            " ↓"
        }
    } else {
        ""
    };
    let text = if active {
        RichText::new(format!("{label}{arrow}"))
            .strong()
            .color(ACCENT_CYAN)
    } else {
        RichText::new(label).strong().color(TEXT_PRIMARY)
    };
    if ui
        .add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Click to sort ascending / descending")
        .clicked()
    {
        if active {
            state.sort_asc = !state.sort_asc;
        } else {
            state.sort_col = Some(col);
            state.sort_asc = true;
        }
    }
}

fn track_display_label(t: &TrackRecord) -> String {
    match (&t.artist, &t.title) {
        (Some(a), Some(title)) => format!("{a} - {title}"),
        _ => t.file_name.clone(),
    }
}

fn status_rank(status: TrackStatus) -> u8 {
    match status {
        TrackStatus::Sorted => 0,
        TrackStatus::Unknown => 1,
        TrackStatus::Dupe => 2,
    }
}

fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}
