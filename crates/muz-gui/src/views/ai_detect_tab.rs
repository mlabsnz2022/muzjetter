use std::path::Path;
use std::time::Duration;

use egui::{ProgressBar, RichText, ScrollArea, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    AiDetectionCounts, AiDetectionRow, AiVerdict, AppConfig, EngineCommand, EngineHandle,
    GenreCount, ReGenreScope, TrackStatus,
};

use crate::audio::AudioPlayer;
use crate::theme::{
    card_frame, format_bytes, responsive_split_bar, status_pill, styled_tab_button, ACCENT_AMBER,
    ACCENT_CYAN, ACCENT_EMERALD, ACCENT_RED, BG_ELEVATED, BORDER_SUBTLE, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::selection::MultiSelectState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiVerdictFilter {
    #[default]
    All,
    LikelyAi,
    Uncertain,
    LikelyHuman,
}

impl AiVerdictFilter {
    pub fn as_db_filter(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::LikelyAi => Some("LikelyAi"),
            Self::Uncertain => Some("Uncertain"),
            Self::LikelyHuman => Some("LikelyHuman"),
        }
    }
}

pub struct AiDetectViewState {
    pub scope: ReGenreScope,
    pub force_rescan: bool,
    pub filter: AiVerdictFilter,
    pub search: String,
    pub selection: MultiSelectState,
    pub pending_scroll_row: Option<usize>,
    pub confirm_permanent_ids: Option<Vec<i64>>,
}

impl Default for AiDetectViewState {
    fn default() -> Self {
        Self {
            scope: ReGenreScope::AllLibrary,
            force_rescan: false,
            filter: AiVerdictFilter::All,
            search: String::new(),
            selection: MultiSelectState::default(),
            pending_scroll_row: None,
            confirm_permanent_ids: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_ai_detect_tab(
    ui: &mut Ui,
    config: &AppConfig,
    model_installed: bool,
    is_busy: bool,
    counts: &AiDetectionCounts,
    rows: &[AiDetectionRow],
    library_genres: &[GenreCount],
    state: &mut AiDetectViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> bool {
    let mut query_changed = false;
    let in_place = config.is_in_place_mode();

    let visible_track_ids: Vec<i64> = rows.iter().map(|r| r.track_id).collect();
    state.selection.retain_visible(&visible_track_ids);
    if !ui.ctx().wants_keyboard_input() && state.confirm_permanent_ids.is_none() {
        let (shift, ctrl) =
            ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));

        let nav_step: Option<(usize, i64)> = if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::S)
        }) {
            state.selection.step_focus(&visible_track_ids, 1, shift)
        } else if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::W)
        }) {
            state.selection.step_focus(&visible_track_ids, -1, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::PageDown)) {
            state.selection.step_focus(&visible_track_ids, 12, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::PageUp)) {
            state.selection.step_focus(&visible_track_ids, -12, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::Home)) {
            state.selection.jump_focus(&visible_track_ids, false, shift)
        } else if ui.input(|i| i.key_pressed(egui::Key::End)) {
            state.selection.jump_focus(&visible_track_ids, true, shift)
        } else {
            None
        };

        if let Some((idx, tid)) = nav_step {
            state.pending_scroll_row = Some(idx);
            if config.auto_play_on_nav && !shift {
                if let Some(r) = rows.get(idx) {
                    audio.play_track(
                        tid,
                        Path::new(&r.file_path),
                        r.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        if ui.input(|i| i.key_pressed(egui::Key::Space)) {
            let target_id = state
                .selection
                .focused_id()
                .or_else(|| visible_track_ids.first().copied());
            if let Some(tid) = target_id {
                if audio.current_track_id() == Some(tid) {
                    audio.toggle_pause();
                } else if let Some((idx, r)) =
                    rows.iter().enumerate().find(|(_, row)| row.track_id == tid)
                {
                    state.selection.handle_row_click(&visible_track_ids, tid, false, false);
                    state.pending_scroll_row = Some(idx);
                    audio.play_track(
                        tid,
                        Path::new(&r.file_path),
                        r.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let delta = if shift { -1 } else { 1 };
            if let Some((idx, tid)) = state.selection.step_focus(&visible_track_ids, delta, false) {
                state.pending_scroll_row = Some(idx);
                if let Some(r) = rows.get(idx) {
                    audio.play_track(
                        tid,
                        Path::new(&r.file_path),
                        r.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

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
        if ui.input(|i| i.key_pressed(egui::Key::X)) {
            state.selection.toggle_highlighted_checked();
        }
        if ctrl && ui.input(|i| i.key_pressed(egui::Key::A)) {
            state.selection.select_all_checked(&visible_track_ids);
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

    // 1. Model & Scan Control Card
    card_frame().show(ui, |ui| {
        let mut download_clicked = false;
        let mut scan_clicked = false;

        responsive_split_bar(
            ui,
            "ai_detect_header_bar",
            820.0,
            |ui| {
                ui.label(
                    RichText::new("AI-Generated Music Detector")
                        .size(17.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                if model_installed {
                    status_pill(
                        ui,
                        "✓ Fakeprint ONNX Ready (Suno/Udio)",
                        ACCENT_EMERALD,
                    );
                } else {
                    status_pill(ui, "Model Not Downloaded (~15 KB)", ACCENT_AMBER);
                }
            },
            |ui| {
                if !model_installed {
                    ui.add_enabled_ui(!is_busy, |ui| {
                        if ui
                            .button(
                                RichText::new("⬇ Download AI Detector Model (~15 KB)")
                                    .strong()
                                    .color(ACCENT_CYAN),
                            )
                            .clicked()
                        {
                            download_clicked = true;
                        }
                    });
                } else {
                    ui.add_enabled_ui(!is_busy, |ui| {
                        if ui
                            .button(
                                RichText::new("▶ Scan Tracks")
                                    .strong()
                                    .color(ACCENT_EMERALD),
                            )
                            .clicked()
                        {
                            scan_clicked = true;
                        }
                    });
                }
            },
        );

        if download_clicked {
            engine.send(EngineCommand::DownloadAiDetectorModel);
        }
        if scan_clicked {
            engine.send(EngineCommand::RunAiDetection {
                scope: state.scope.clone(),
                force_rescan: state.force_rescan,
            });
        }

        ui.add_space(4.0);
        if !model_installed {
            ui.label(
                RichText::new(
                    "Analyzes 1-8 kHz spectral deconvolution fakeprints locally in pure Rust (Suno ≤ v5 & Udio ≤ v1.5) plus metadata hints. Download the ~15 KB ONNX model once to scan your library.",
                )
                .size(12.0)
                .color(TEXT_MUTED),
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                let scope_text = match &state.scope {
                    ReGenreScope::AllLibrary => "All Library Tracks".to_string(),
                    ReGenreScope::SortedOnly => if in_place {
                        "Tagged Tracks Only".to_string()
                    } else {
                        "Sorted Tracks Only".to_string()
                    },
                    ReGenreScope::UnknownOnly => if in_place {
                        "Untagged Tracks Only".to_string()
                    } else {
                        "UNKNOWN Folder Only".to_string()
                    },
                    ReGenreScope::Genre(g) => format!("{} ({})", g, g),
                };
                let scope_display = match &state.scope {
                    ReGenreScope::Genre(g) => format!("Genre: {g}"),
                    _ => scope_text,
                };
                ui.label(RichText::new("Scope:").color(TEXT_MUTED));
                egui::ComboBox::from_id_salt("ai_detect_scope_combo")
                    .selected_text(scope_display)
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.scope,
                            ReGenreScope::AllLibrary,
                            "All Library Tracks",
                        );
                        ui.selectable_value(
                            &mut state.scope,
                            ReGenreScope::SortedOnly,
                            if in_place {
                                "Tagged Tracks Only"
                            } else {
                                "Sorted Tracks Only"
                            },
                        );
                        ui.selectable_value(
                            &mut state.scope,
                            ReGenreScope::UnknownOnly,
                            if in_place {
                                "Untagged Tracks Only"
                            } else {
                                "UNKNOWN Folder Only"
                            },
                        );
                        if !library_genres.is_empty() {
                            ui.separator();
                            for g in library_genres {
                                ui.selectable_value(
                                    &mut state.scope,
                                    ReGenreScope::Genre(g.genre.clone()),
                                    format!("{} ({})", g.genre, g.count),
                                );
                            }
                        }
                    });

                ui.separator();
                ui.checkbox(&mut state.force_rescan, "Re-scan already checked")
                    .on_hover_text("Also re-check tracks that already have an AI score in SQLite");
            });

            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "Note: Spectral fakeprint analysis works best on tracks ≥ 10 seconds and targets AI neural vocoder artifacts (Suno/Udio). Always review before moving or deleting.",
                )
                .size(11.5)
                .color(TEXT_MUTED),
            );
        }
    });

    ui.add_space(6.0);

    // 2. Verdict Subtabs + Search
    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let tabs = [
                (format!("All ({})", counts.total), AiVerdictFilter::All),
                (
                    format!("Likely AI ({})", counts.likely_ai),
                    AiVerdictFilter::LikelyAi,
                ),
                (
                    format!("Uncertain ({})", counts.uncertain),
                    AiVerdictFilter::Uncertain,
                ),
                (
                    format!("Likely Human ({})", counts.likely_human),
                    AiVerdictFilter::LikelyHuman,
                ),
            ];
            for (label, f) in tabs {
                if styled_tab_button(ui, state.filter == f, &label, TEXT_PRIMARY).clicked() {
                    state.filter = f;
                    query_changed = true;
                }
            }

            ui.separator();
            ui.label(RichText::new("Search:").color(TEXT_MUTED));
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.search)
                    .hint_text("Track, genre, peak or tag hint…")
                    .desired_width(210.0),
            );
            if resp.changed() {
                query_changed = true;
            }
        });
    });

    ui.add_space(6.0);

    if rows.is_empty() {
        card_frame().show(ui, |ui| {
            let msg = if counts.total == 0 {
                if model_installed {
                    "No AI scan results yet. Pick a Scope above and click '▶ Scan Tracks'."
                } else {
                    "Download the ~15 KB AI Detector ONNX model above, then click '▶ Scan Tracks'."
                }
            } else {
                "No tracks match the current AI Detector filter/search."
            };
            ui.label(RichText::new(msg).color(TEXT_MUTED));
        });
        return query_changed;
    }

    // 3. Multi-select Bulk Action Bar
    let selected_bytes: u64 = rows
        .iter()
        .filter(|r| state.selection.is_checked(r.track_id))
        .map(|r| r.file_size)
        .sum();
    let selected_vec: Vec<i64> = state.selection.checked_ids.iter().copied().collect();
    let any_selected = !selected_vec.is_empty();
    let has_output_dir = config.output_dir.is_some();

    card_frame().show(ui, |ui| {
        let mut tag_ai_clicked = false;
        let mut move_ai_clicked = false;
        let mut recycle_clicked = false;
        let mut permanent_clicked = false;
        let selected_count = selected_vec.len();
        let highlight_count = state.selection.highlighted_ids.len();

        responsive_split_bar(
            ui,
            "ai_detect_batch_bar",
            940.0,
            |ui| {
                if ui.button("Select All").clicked() {
                    state.selection.select_all_checked(&visible_track_ids);
                }
                if ui.button("Select None").clicked() {
                    state.selection.clear_checked();
                }

                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{selected_count} selected • {}",
                        format_bytes(selected_bytes)
                    ))
                    .strong()
                    .color(if any_selected {
                        ACCENT_CYAN
                    } else {
                        TEXT_MUTED
                    }),
                );
                if highlight_count > 0 {
                    status_pill(ui, &format!("{highlight_count} highlighted"), TEXT_MUTED);
                }
                ui.label(
                    RichText::new("Tip: Shift/Ctrl+click rows, then tick one box")
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
            },
            |ui| {
                ui.add_enabled_ui(any_selected && (in_place || has_output_dir), |ui| {
                    if in_place {
                        if ui
                            .button(
                                RichText::new("🏷 Tag Comment [AI?]")
                                    .strong()
                                    .color(ACCENT_CYAN),
                            )
                            .on_hover_text(
                                "Appends [AI?] to selected tracks' Comment tag in place without moving files",
                            )
                            .clicked()
                        {
                            tag_ai_clicked = true;
                        }
                    } else if ui
                        .button(
                            RichText::new("Move to AI_GENERATED")
                                .strong()
                                .color(ACCENT_CYAN),
                        )
                        .on_hover_text("Moves selected tracks into <Output Folder>\\AI_GENERATED\\")
                        .clicked()
                    {
                        move_ai_clicked = true;
                    }
                });

                ui.add_enabled_ui(any_selected, |ui| {
                    if ui
                        .button(RichText::new("Move Selected to Recycle Bin").color(ACCENT_AMBER))
                        .clicked()
                    {
                        recycle_clicked = true;
                    }
                    if ui
                        .button(RichText::new("Delete Permanently…").color(ACCENT_RED))
                        .clicked()
                    {
                        permanent_clicked = true;
                    }
                });
            },
        );

        if tag_ai_clicked {
            if let Some(playing_id) = audio.current_track_id() {
                if selected_vec.contains(&playing_id) {
                    audio.stop();
                }
            }
            engine.send(EngineCommand::TagTracksAsAi {
                track_ids: selected_vec.clone(),
            });
            state.selection.clear_checked();
        }
        if move_ai_clicked {
            if let Some(playing_id) = audio.current_track_id() {
                if selected_vec.contains(&playing_id) {
                    audio.stop();
                }
            }
            engine.send(EngineCommand::MoveTracksToAiFolder {
                track_ids: selected_vec.clone(),
            });
            state.selection.clear_checked();
        }
        if recycle_clicked {
            if let Some(playing_id) = audio.current_track_id() {
                if selected_vec.contains(&playing_id) {
                    audio.stop();
                }
            }
            engine.send(EngineCommand::DeleteTracks {
                ids: selected_vec.clone(),
                permanent: false,
            });
            state.selection.clear_checked();
        }
        if permanent_clicked {
            state.confirm_permanent_ids = Some(selected_vec.clone());
        }
    });

    ui.add_space(6.0);

    // 4. Detection Results Table
    let all_selected = !visible_track_ids.is_empty()
        && visible_track_ids
            .iter()
            .all(|id| state.selection.is_checked(*id));
    let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));

    card_frame().show(ui, |ui| {
        ScrollArea::horizontal()
            .id_salt("ai_detect_table_hscroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut table = TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .sense(egui::Sense::click())
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::exact(28.0))
                    .column(Column::remainder().at_least(280.0))
                    .column(Column::initial(100.0).at_least(70.0))
                    .column(Column::initial(95.0).at_least(80.0))
                    .column(Column::initial(110.0).at_least(90.0))
                    .column(Column::initial(260.0).at_least(150.0))
                    .column(Column::initial(135.0).at_least(115.0));
                if let Some(scroll_idx) = state.pending_scroll_row.take() {
                    table = table.scroll_to_row(scroll_idx, None);
                }
                table
            .header(24.0, |mut header| {
                header.col(|ui| {
                    let mut hdr_checked = all_selected;
                    if ui.checkbox(&mut hdr_checked, "").changed() {
                        if hdr_checked {
                            state.selection.select_all_checked(&visible_track_ids);
                        } else {
                            state.selection.clear_checked();
                        }
                    }
                });
                header.col(|ui| {
                    ui.strong("Track (click to play / stop)");
                });
                header.col(|ui| {
                    ui.strong("Genre");
                });
                header.col(|ui| {
                    ui.strong("Verdict");
                });
                header.col(|ui| {
                    ui.strong("AI Score");
                });
                header.col(|ui| {
                    ui.strong("Evidence & Tag Hints");
                });
                header.col(|ui| {
                    ui.strong("Actions");
                });
            })
            .body(|body| {
                body.rows(30.0, rows.len(), |mut row| {
                    let r = &rows[row.index()];
                    let is_playing_row = audio.current_track_id() == Some(r.track_id);
                    row.set_selected(state.selection.is_highlighted(r.track_id));
                    let mut row_click_handled = false;

                    row.col(|ui| {
                        let mut checked = state.selection.is_checked(r.track_id);
                        if ui.checkbox(&mut checked, "").changed() {
                            state.selection.handle_checkbox_toggle(
                                &visible_track_ids,
                                r.track_id,
                                checked,
                                shift,
                            );
                            row_click_handled = true;
                        }
                    });

                    row.col(|ui| {
                        let label = row_display_label(r);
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
                                        "Click to stop • Shift/Ctrl+click to select • {}",
                                        r.file_path
                                    )
                                } else {
                                    format!(
                                        "Click to play • Shift/Ctrl+click to select • {}",
                                        r.file_path
                                    )
                                });
                            if resp.clicked() {
                                if shift || ctrl {
                                    state.selection.handle_row_click(
                                        &visible_track_ids,
                                        r.track_id,
                                        shift,
                                        ctrl,
                                    );
                                } else {
                                    if audio.current_track_id() == Some(r.track_id) {
                                        audio.stop();
                                    } else {
                                        audio.play_track(
                                            r.track_id,
                                            Path::new(&r.file_path),
                                            r.duration_secs,
                                            config.needle_drop_preview,
                                        );
                                    }
                                    state.selection.handle_row_click(
                                        &visible_track_ids,
                                        r.track_id,
                                        false,
                                        false,
                                    );
                                }
                                row_click_handled = true;
                            }
                            resp.context_menu(|ui| {
                                render_ai_row_context_menu(
                                    ui,
                                    r,
                                    has_output_dir,
                                    in_place,
                                    config.needle_drop_preview,
                                    &visible_track_ids,
                                    state,
                                    audio,
                                    engine,
                                );
                            });

                            if is_playing_row {
                                ui.add_space(6.0);
                                let pause_icon = if audio.is_paused() { "▶" } else { "||" };
                                if ui.small_button(pause_icon).clicked() {
                                    audio.toggle_pause();
                                    row_click_handled = true;
                                }
                                let total_secs = audio.total_duration().as_secs_f64().max(0.1);
                                let mut pos_secs =
                                    audio.position().as_secs_f64().clamp(0.0, total_secs);
                                ui.push_id(("ai_scrub", r.track_id), |ui| {
                                    ui.style_mut().spacing.slider_width = 150.0;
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
                                        "{}/{}",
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
                        let col = if r.genre.eq_ignore_ascii_case("AI_GENERATED") {
                            ACCENT_RED
                        } else {
                            ACCENT_CYAN
                        };
                        ui.label(RichText::new(&r.genre).strong().color(col));
                    });

                    row.col(|ui| {
                        let (lbl, col) = match r.verdict {
                            AiVerdict::LikelyAi => ("Likely AI", ACCENT_RED),
                            AiVerdict::Uncertain => ("Uncertain", ACCENT_AMBER),
                            AiVerdict::LikelyHuman => ("Likely Human", ACCENT_EMERALD),
                        };
                        status_pill(ui, lbl, col);
                    });

                    row.col(|ui| {
                        let score_color = match r.verdict {
                            AiVerdict::LikelyAi => ACCENT_RED,
                            AiVerdict::Uncertain => ACCENT_AMBER,
                            AiVerdict::LikelyHuman => ACCENT_EMERALD,
                        };
                        ui.add_sized(
                            [98.0, 16.0],
                            ProgressBar::new(r.ai_probability)
                                .fill(score_color)
                                .text(format!("{:.1}%", r.ai_probability * 100.0)),
                        );
                    });

                    row.col(|ui| {
                        ui.label(RichText::new(&r.evidence).size(11.0).color(TEXT_MUTED))
                            .on_hover_text(&r.evidence);
                    });

                    row.col(|ui| {
                        let already_ai_folder = r.genre.eq_ignore_ascii_case("AI_GENERATED");
                        if in_place && r.status != TrackStatus::Dupe {
                            if ui
                                .small_button("🏷 Tag [AI?]")
                                .on_hover_text("Append [AI?] to embedded Comment tag in place")
                                .clicked()
                            {
                                if audio.current_track_id() == Some(r.track_id) {
                                    audio.stop();
                                }
                                engine.send(EngineCommand::TagTracksAsAi {
                                    track_ids: vec![r.track_id],
                                });
                                row_click_handled = true;
                            }
                        } else if !in_place
                            && has_output_dir
                            && r.status != TrackStatus::Dupe
                            && !already_ai_folder
                        {
                            if ui
                                .small_button("→ AI_GENERATED")
                                .on_hover_text("Move track to <Output Folder>\\AI_GENERATED\\")
                                .clicked()
                            {
                                if audio.current_track_id() == Some(r.track_id) {
                                    audio.stop();
                                }
                                engine.send(EngineCommand::MoveTracksToAiFolder {
                                    track_ids: vec![r.track_id],
                                });
                                row_click_handled = true;
                            }
                        } else if already_ai_folder {
                            status_pill(ui, "In AI_GENERATED", ACCENT_RED);
                        }
                        if let Some(parent) = Path::new(&r.file_path).parent() {
                            if ui.small_button("📁").on_hover_text("Open folder").clicked() {
                                open_in_explorer(parent);
                                row_click_handled = true;
                            }
                        }
                    });

                    let row_resp = row.response();
                    if !row_click_handled && row_resp.clicked() {
                        state.selection.handle_row_click(
                            &visible_track_ids,
                            r.track_id,
                            shift,
                            ctrl,
                        );
                    }
                    row_resp.context_menu(|ui| {
                        render_ai_row_context_menu(
                            ui,
                            r,
                            has_output_dir,
                            in_place,
                            config.needle_drop_preview,
                            &visible_track_ids,
                            state,
                            audio,
                            engine,
                        );
                    });
                });
            });
        });
    });

    // Confirmation modal for Permanent Deletion
    if let Some(ids) = state.confirm_permanent_ids.clone() {
        egui::Window::new("Confirm Permanent Track Deletion (AI Detector)")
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
                    RichText::new(
                        "These files will bypass the Windows Recycle Bin and cannot be recovered.",
                    )
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                egui::Frame::none()
                    .fill(BG_ELEVATED)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::same(8.0))
                    .show(ui, |ui| {
                        for r in rows
                            .iter()
                            .filter(|row| ids.contains(&row.track_id))
                            .take(6)
                        {
                            ui.label(
                                RichText::new(format!(
                                    "• {} ({:.1}%)",
                                    r.file_name,
                                    r.ai_probability * 100.0
                                ))
                                .size(11.5),
                            );
                        }
                        if ids.len() > 6 {
                            ui.label(
                                RichText::new(format!("… and {} more", ids.len() - 6))
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
                ui.add_space(8.0);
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

    query_changed
}

fn row_display_label(r: &AiDetectionRow) -> String {
    match (&r.artist, &r.title) {
        (Some(a), Some(t)) => format!("{a} - {t}"),
        _ => r.file_name.clone(),
    }
}

fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

#[allow(clippy::too_many_arguments)]
fn render_ai_row_context_menu(
    ui: &mut Ui,
    r: &AiDetectionRow,
    has_output_dir: bool,
    in_place: bool,
    needle_drop_25: bool,
    visible_track_ids: &[i64],
    state: &mut AiDetectViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) {
    let target_ids: Vec<i64> =
        if state.selection.is_checked(r.track_id) && state.selection.checked_ids.len() > 1 {
            state.selection.checked_ids.iter().copied().collect()
        } else if state.selection.is_highlighted(r.track_id)
            && state.selection.highlighted_ids.len() > 1
        {
            state.selection.highlighted_ids.iter().copied().collect()
        } else {
            state
                .selection
                .handle_row_click(visible_track_ids, r.track_id, false, false);
            vec![r.track_id]
        };

    let is_playing = audio.current_track_id() == Some(r.track_id);
    if ui
        .button(if is_playing {
            "⏹ Stop Preview"
        } else {
            "▶ Play Preview"
        })
        .clicked()
    {
        if is_playing {
            audio.stop();
        } else {
            audio.play_track(
                r.track_id,
                Path::new(&r.file_path),
                r.duration_secs,
                needle_drop_25,
            );
        }
        ui.close_menu();
    }

    if in_place {
        if ui.button("🏷 Tag Comment [AI?]").clicked() {
            if let Some(playing_id) = audio.current_track_id() {
                if target_ids.contains(&playing_id) {
                    audio.stop();
                }
            }
            engine.send(EngineCommand::TagTracksAsAi {
                track_ids: target_ids.clone(),
            });
            for id in &target_ids {
                state.selection.checked_ids.remove(id);
            }
            ui.close_menu();
        }
    } else if has_output_dir
        && !r.genre.eq_ignore_ascii_case("AI_GENERATED")
        && ui.button("🤖 Move to AI_GENERATED").clicked()
    {
        if let Some(playing_id) = audio.current_track_id() {
            if target_ids.contains(&playing_id) {
                audio.stop();
            }
        }
        engine.send(EngineCommand::MoveTracksToAiFolder {
            track_ids: target_ids.clone(),
        });
        for id in &target_ids {
            state.selection.checked_ids.remove(id);
        }
        ui.close_menu();
    }

    if let Some(parent) = Path::new(&r.file_path).parent() {
        if ui.button("📁 Show in Explorer").clicked() {
            open_in_explorer(parent);
            ui.close_menu();
        }
    }
    if ui.button("📋 Copy File Path").clicked() {
        ui.ctx().copy_text(r.file_path.clone());
        ui.close_menu();
    }
    ui.separator();
    if ui
        .button(RichText::new("🗑 Move to Recycle Bin").color(ACCENT_AMBER))
        .clicked()
    {
        if let Some(playing_id) = audio.current_track_id() {
            if target_ids.contains(&playing_id) {
                audio.stop();
            }
        }
        engine.send(EngineCommand::DeleteTracks {
            ids: target_ids.clone(),
            permanent: false,
        });
        for id in &target_ids {
            state.selection.checked_ids.remove(id);
        }
        ui.close_menu();
    }
    if ui
        .button(RichText::new("Delete Permanently…").color(ACCENT_RED))
        .clicked()
    {
        state.confirm_permanent_ids = Some(target_ids);
        ui.close_menu();
    }
}
