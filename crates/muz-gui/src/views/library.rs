use std::path::Path;

use egui::{RichText, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    AppConfig, EngineCommand, EngineHandle, GenreEngine, TrackFilter, TrackRecord, TrackStatus,
};

use crate::theme::{
    card_frame, format_bytes, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD,
    ACCENT_PURPLE, TEXT_MUTED,
};
use crate::views::dashboard::open_in_explorer;

pub struct LibraryViewState {
    pub filter: TrackFilter,
    pub search: String,
    pub genre_filter: Option<String>,
    pub assign_target_track_id: Option<i64>,
    pub assign_genre_input: String,
}

impl Default for LibraryViewState {
    fn default() -> Self {
        Self {
            filter: TrackFilter::All,
            search: String::new(),
            genre_filter: None,
            assign_target_track_id: None,
            assign_genre_input: String::new(),
        }
    }
}

pub fn render_library(
    ui: &mut Ui,
    config: &AppConfig,
    tracks: &[TrackRecord],
    state: &mut LibraryViewState,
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
                if ui.selectable_label(state.filter == f, label).clicked() {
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
                ui.label(
                    RichText::new(format!("Showing {} track(s)", tracks.len()))
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            });
        });
    });

    ui.add_space(6.0);

    if tracks.is_empty() {
        card_frame().show(ui, |ui| {
            ui.label(RichText::new("No tracks match the current filter.").color(TEXT_MUTED));
        });
        return query_changed;
    }

    card_frame().show(ui, |ui| {
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::initial(240.0).at_least(140.0))
            .column(Column::initial(120.0).at_least(80.0))
            .column(Column::initial(95.0).at_least(70.0))
            .column(Column::initial(80.0).at_least(60.0))
            .column(Column::initial(85.0).at_least(65.0))
            .column(Column::remainder().at_least(160.0))
            .header(22.0, |mut header| {
                header.col(|ui| {
                    ui.strong("Track / Filename");
                });
                header.col(|ui| {
                    ui.strong("Genre");
                });
                header.col(|ui| {
                    ui.strong("Source");
                });
                header.col(|ui| {
                    ui.strong("Size");
                });
                header.col(|ui| {
                    ui.strong("Status");
                });
                header.col(|ui| {
                    ui.strong("Actions");
                });
            })
            .body(|body| {
                body.rows(26.0, tracks.len(), |mut row| {
                    let t = &tracks[row.index()];
                    row.col(|ui| {
                        let label = match (&t.artist, &t.title) {
                            (Some(a), Some(title)) => format!("{a} - {title}"),
                            _ => t.file_name.clone(),
                        };
                        ui.label(label).on_hover_text(&t.file_path);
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
                    });
                    row.col(|ui| {
                        if t.status != TrackStatus::Dupe
                            && ui.small_button("Assign Genre").clicked()
                        {
                            state.assign_target_track_id = Some(t.id);
                            state.assign_genre_input = if t.genre == "UNKNOWN" {
                                String::new()
                            } else {
                                t.genre.clone()
                            };
                        }
                        if let Some(parent) = Path::new(&t.file_path).parent() {
                            if ui.small_button("📁").on_hover_text("Open folder").clicked() {
                                open_in_explorer(parent);
                            }
                        }
                    });
                });
            });
    });

    // Inline modal to manually assign a genre (especially useful for UNKNOWN files)
    if let Some(track_id) = state.assign_target_track_id {
        let genre_engine = GenreEngine::new(&config.genre_aliases);
        let suggestions = genre_engine.known_genres();

        egui::Window::new("Assign Genre Folder")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label("Enter or pick a destination genre folder:");
                ui.add(
                    egui::TextEdit::singleline(&mut state.assign_genre_input)
                        .hint_text("e.g. Melodic Techno")
                        .desired_width(240.0),
                );
                ui.add_space(4.0);
                egui::ComboBox::from_label("Quick pick")
                    .selected_text("Choose known genre…")
                    .show_ui(ui, |ui| {
                        for g in &suggestions {
                            if ui.selectable_label(false, g).clicked() {
                                state.assign_genre_input = g.clone();
                            }
                        }
                    });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let can_apply = !state.assign_genre_input.trim().is_empty();
                    ui.add_enabled_ui(can_apply, |ui| {
                        if ui.button("Move Track").clicked() {
                            engine.send(EngineCommand::ReassignTrackGenre {
                                track_id,
                                new_genre: state.assign_genre_input.trim().to_string(),
                            });
                            state.assign_target_track_id = None;
                        }
                    });
                    if ui.button("Cancel").clicked() {
                        state.assign_target_track_id = None;
                    }
                });
            });
    }

    query_changed
}
