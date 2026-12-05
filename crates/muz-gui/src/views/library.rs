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
    ACCENT_EMERALD, ACCENT_PURPLE, ACCENT_RED, BG_ELEVATED, BORDER_SUBTLE, TEXT_MUTED,
    TEXT_PRIMARY,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::selection::MultiSelectState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Genre,
    Source,
    Size,
    Status,
}

#[derive(Default)]
pub struct LibraryViewState {
    pub filter: TrackFilter,
    pub search: String,
    pub genre_filter: Option<String>,
    pub sort_col: Option<SortColumn>,
    pub sort_asc: bool,
    pub selection: MultiSelectState,
    pub confirm_permanent_ids: Option<Vec<i64>>,
    pub assign_target_track_ids: Vec<i64>,
    pub assign_genre_input: String,
    pub assign_just_opened: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn render_library(
    ui: &mut Ui,
    config: &AppConfig,
    tracks: &[TrackRecord],
    library_genres: &[GenreCount],
    ai_badges: &HashMap<i64, (AiVerdict, f32)>,
    is_rescanning_db: bool,
    state: &mut LibraryViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> bool {
    let mut query_changed = false;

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
                    query_changed = true;
                }
            }

            ui.separator();

            ui.label(RichText::new("Search:").color(TEXT_MUTED));
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.search)
                    .hint_text("Filename, artist, title, genre…")
                    .desired_width(220.0),
            );
            if resp.changed() {
                query_changed = true;
            }

            if let Some(ref gf) = state.genre_filter.clone() {
                status_pill(ui, &format!("Genre: {gf}"), ACCENT_CYAN);
                if ui.small_button("Clear Genre").clicked() {
                    state.genre_filter = None;
                    query_changed = true;
                }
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
    });

    ui.add_space(6.0);

    if tracks.is_empty() {
        state.selection.retain_visible(&[]);
        card_frame().show(ui, |ui| {
            ui.label(RichText::new("No tracks match the current filter.").color(TEXT_MUTED));
        });
        return query_changed;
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

    if !ui.ctx().wants_keyboard_input() {
        if ui.input(|i| i.key_pressed(egui::Key::Space)) {
            state.selection.toggle_highlighted_checked();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.selection.clear_highlight();
        }
    }

    // Multi-select & bulk deletion bar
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
            ui.label(
                RichText::new("Tip: Shift/Ctrl+click rows, then tick one box")
                    .size(11.0)
                    .color(TEXT_MUTED),
            );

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
                        .on_hover_text("Move all selected tracks into a genre folder")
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

    card_frame().show(ui, |ui| {
        TableBuilder::new(ui)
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
            .column(Column::initial(135.0).at_least(120.0))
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
                                    format!("Click to stop • Shift/Ctrl+click to select • {}", t.file_path)
                                } else {
                                    format!("Click to play • Shift/Ctrl+click to select • {}", t.file_path)
                                });

                            if resp.clicked() {
                                if shift || ctrl {
                                    state
                                        .selection
                                        .handle_row_click(&sorted_ids, t.id, shift, ctrl);
                                } else {
                                    audio.toggle_track(
                                        t.id,
                                        Path::new(&t.file_path),
                                        t.duration_secs,
                                    );
                                }
                                row_click_handled = true;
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
                        ui.label(RichText::new(&t.genre).strong().color(ACCENT_CYAN));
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

                    if !row_click_handled && row.response().clicked() {
                        state
                            .selection
                            .handle_row_click(&sorted_ids, t.id, shift, ctrl);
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

        let genre_engine = GenreEngine::new(&config.genre_aliases);
        let mut all_genres: BTreeSet<String> = genre_engine.known_genres().into_iter().collect();
        for g in library_genres {
            if !g.genre.is_empty() && g.genre != "UNKNOWN" && g.genre != "DUPES" {
                all_genres.insert(g.genre.clone());
            }
        }

        let needle = state.assign_genre_input.trim().to_lowercase();
        let mut filtered: Vec<String> = all_genres
            .into_iter()
            .filter(|g| needle.is_empty() || g.to_lowercase().contains(&needle))
            .collect();
        filtered.sort_by(|a, b| {
            let a_prefix = !needle.is_empty() && a.to_lowercase().starts_with(&needle);
            let b_prefix = !needle.is_empty() && b.to_lowercase().starts_with(&needle);
            b_prefix
                .cmp(&a_prefix)
                .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
        });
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
                        if let Some(playing_id) = audio.current_track_id() {
                            if target_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::ReassignTracksGenre {
                            track_ids: target_ids.clone(),
                            new_genre: state.assign_genre_input.trim().to_string(),
                        });
                        for id in &target_ids {
                            state.selection.checked_ids.remove(id);
                        }
                        state.assign_target_track_ids.clear();
                    }
                    if ui.button("Cancel").clicked() {
                        state.assign_target_track_ids.clear();
                    }
                });
            });
    }

    query_changed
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
