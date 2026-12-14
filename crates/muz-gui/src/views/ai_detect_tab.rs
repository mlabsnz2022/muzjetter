use std::cmp::Ordering;
use std::path::Path;

use egui::{ProgressBar, RichText, ScrollArea, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    AiDetectionCounts, AiDetectionRow, AiVerdict, AppConfig, EngineCommand, EngineHandle,
    GenreCount, ReGenreScope, TrackStatus, EXTRA_METADATA_COLUMNS,
};

use crate::audio::{
    next_track_index_after_delete, render_inline_scrubber, shift_digit_seek_fraction, AudioPlayer,
    PlaybackQueueItem, PlaybackSource,
};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_red, adaptive_table_prepare,
    adaptive_table_record_widths, bg_elevated, border_subtle, compact_vector_toggle_button,
    format_bytes, full_width_card, list_header_height, list_row_height, list_text_secondary_size,
    list_text_size, prominent_search_bar, responsive_split_bar, status_pill, styled_tab_button,
    text_muted, text_primary, ui_icon_button, TableColumnSpec, UiIcon,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::playlist::start_track_drag;
use crate::views::selection::MultiSelectState;
use crate::views::table_meta::{
    compare_meta_column, render_meta_cell, TrackMetaColumn, TrackMetaView,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiSortColumn {
    Track,
    Genre,
    Verdict,
    #[default]
    AiScore,
    Meta(TrackMetaColumn),
}

impl AiSortColumn {
    pub fn label(self) -> &'static str {
        match self {
            Self::Track => "Track",
            Self::Genre => "Genre",
            Self::Verdict => "Verdict",
            Self::AiScore => "AI Score",
            Self::Meta(m) => m.label(),
        }
    }

    pub fn default_asc(self) -> bool {
        match self {
            Self::Track | Self::Genre => true,
            Self::Verdict | Self::AiScore => false,
            Self::Meta(m) => m.default_asc(),
        }
    }
}

pub struct AiDetectViewState {
    pub scope: ReGenreScope,
    pub force_rescan: bool,
    pub filter: AiVerdictFilter,
    pub search: String,
    pub focus_search_requested: bool,
    pub sort_col: AiSortColumn,
    pub sort_asc: bool,
    pub selection: MultiSelectState,
    pub last_visible_ids: Vec<i64>,
    pub pending_scroll_row: Option<usize>,
    pub pending_autoplay_focus_id: Option<i64>,
    pub confirm_permanent_ids: Option<Vec<i64>>,
}

impl Default for AiDetectViewState {
    fn default() -> Self {
        Self {
            scope: ReGenreScope::AllLibrary,
            force_rescan: false,
            filter: AiVerdictFilter::All,
            search: String::new(),
            focus_search_requested: false,
            sort_col: AiSortColumn::AiScore,
            sort_asc: false,
            selection: MultiSelectState::default(),
            last_visible_ids: Vec::new(),
            pending_scroll_row: None,
            pending_autoplay_focus_id: None,
            confirm_permanent_ids: None,
        }
    }
}

#[derive(Default)]
pub struct AiDetectRenderOutcome {
    pub query_changed: bool,
    pub config_changed: bool,
    pub toggle_playlist_panel: bool,
    pub add_to_playlist_ids: Vec<i64>,
}

#[allow(clippy::too_many_arguments)]
fn delete_ai_tracks(
    targets: &[i64],
    permanent: bool,
    sorted_rows: &[&AiDetectionRow],
    visible_track_ids: &[i64],
    state: &mut AiDetectViewState,
    config: &AppConfig,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) {
    if targets.is_empty() {
        return;
    }
    if config.auto_play_next_on_delete {
        if let Some(next_idx) = next_track_index_after_delete(visible_track_ids, targets) {
            if let Some(next_row) = sorted_rows.get(next_idx) {
                state
                    .selection
                    .handle_row_click(visible_track_ids, next_row.track_id, false, false);
                state.pending_scroll_row = Some(next_idx);
                audio.play_track(
                    next_row.track_id,
                    Path::new(&next_row.file_path),
                    next_row.duration_secs,
                    config.needle_drop_preview,
                );
                let q = sorted_rows
                    .iter()
                    .filter(|r| !targets.contains(&r.track_id))
                    .map(|r| {
                        PlaybackQueueItem::new(
                            r.track_id,
                            std::path::PathBuf::from(&r.file_path),
                            r.duration_secs,
                        )
                    })
                    .collect();
                audio.set_playback_queue(PlaybackSource::AiDetector, q);
            }
        }
    }
    if audio
        .current_track_id()
        .is_some_and(|playing_id| targets.contains(&playing_id))
    {
        audio.stop();
    }
    engine.send(EngineCommand::DeleteTracks {
        ids: targets.to_vec(),
        permanent,
    });
    for id in targets {
        state.selection.checked_ids.remove(id);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_ai_detect_tab(
    ui: &mut Ui,
    config: &mut AppConfig,
    model_installed: bool,
    is_busy: bool,
    counts: &AiDetectionCounts,
    rows: &[AiDetectionRow],
    library_genres: &[GenreCount],
    active_playlist_name: &str,
    playlist_panel_visible: bool,
    state: &mut AiDetectViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> AiDetectRenderOutcome {
    let mut outcome = AiDetectRenderOutcome::default();
    let in_place = config.is_in_place_mode();

    let mut sorted_rows: Vec<&AiDetectionRow> = rows.iter().collect();
    sorted_rows.sort_by(|a, b| compare_ai_rows(a, b, state.sort_col, state.sort_asc));

    let visible_track_ids: Vec<i64> = sorted_rows.iter().map(|r| r.track_id).collect();
    state.last_visible_ids = visible_track_ids.clone();
    state.selection.retain_visible(&visible_track_ids);
    if let Some(aid) = state.pending_autoplay_focus_id.take() {
        if let Some(idx) = visible_track_ids.iter().position(|&id| id == aid) {
            state
                .selection
                .handle_row_click(&visible_track_ids, aid, false, false);
            state.pending_scroll_row = Some(idx);
        }
    }
    let mut sync_playback_queue = audio.queue_source() == Some(PlaybackSource::AiDetector)
        && audio
            .current_track_id()
            .is_some_and(|cid| visible_track_ids.contains(&cid));
    if !ui.ctx().wants_keyboard_input()
        && state.confirm_permanent_ids.is_none()
        && !crate::theme::is_set_builder_focused(ui.ctx())
    {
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
                } else if let Some((idx, r)) = sorted_rows
                    .iter()
                    .enumerate()
                    .find(|(_, row)| row.track_id == tid)
                {
                    state.selection.handle_row_click(&visible_track_ids, tid, false, false);
                    state.pending_scroll_row = Some(idx);
                    audio.play_track(
                        tid,
                        Path::new(&r.file_path),
                        r.duration_secs,
                        config.needle_drop_preview,
                    );
                    sync_playback_queue = true;
                }
            }
        }

        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let delta = if shift { -1 } else { 1 };
            if let Some((idx, tid)) = state.selection.step_focus(&visible_track_ids, delta, false) {
                state.pending_scroll_row = Some(idx);
                if let Some(r) = sorted_rows.get(idx) {
                    audio.play_track(
                        tid,
                        Path::new(&r.file_path),
                        r.duration_secs,
                        config.needle_drop_preview,
                    );
                    sync_playback_queue = true;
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
        if let Some(frac) = shift_digit_seek_fraction(ui) {
            audio.seek_fraction(frac);
        }
        if ui.input(|i| i.key_pressed(egui::Key::M)) {
            audio.toggle_mute();
        }
        if !ctrl && ui.input(|i| !i.modifiers.alt && i.key_pressed(egui::Key::P)) {
            let mut targets: Vec<i64> = if !state.selection.checked_ids.is_empty() {
                visible_track_ids
                    .iter()
                    .copied()
                    .filter(|id| state.selection.is_checked(*id))
                    .collect()
            } else if !state.selection.highlighted_ids.is_empty() {
                visible_track_ids
                    .iter()
                    .copied()
                    .filter(|id| state.selection.is_highlighted(*id))
                    .collect()
            } else if let Some(fid) = state.selection.focused_id() {
                vec![fid]
            } else {
                Vec::new()
            };
            if targets.is_empty() {
                if let Some(playing_id) = audio.current_track_id() {
                    targets.push(playing_id);
                }
            }
            if !targets.is_empty() {
                outcome.add_to_playlist_ids = targets;
            }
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
            delete_ai_tracks(
                &targets,
                false,
                &sorted_rows,
                &visible_track_ids,
                state,
                config,
                audio,
                engine,
            );
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.selection.clear_highlight();
        }
    }

    // 1. Model & Scan Control Card
    full_width_card(ui, |ui| {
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
                        .color(text_primary()),
                );
                if !model_installed {
                    status_pill(ui, "Model Not Downloaded (~15 KB)", accent_amber());
                }
            },
            |ui| {
                if !model_installed {
                    ui.add_enabled_ui(!is_busy, |ui| {
                        if ui
                            .button(
                                RichText::new("⬇ Download AI Detector Model (~15 KB)")
                                    .strong()
                                    .color(accent_cyan()),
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
                                    .color(accent_emerald()),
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
                .color(text_muted()),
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
                    ReGenreScope::TrackIds(ids) => format!("{} Selected Track(s)", ids.len()),
                };
                let scope_display = match &state.scope {
                    ReGenreScope::Genre(g) => format!("Genre: {g}"),
                    _ => scope_text,
                };
                ui.label(RichText::new("Scope:").color(text_muted()));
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
                .color(text_muted()),
            );
        }
    });

    ui.add_space(6.0);

    // 2. Verdict Subtabs + Search
    full_width_card(ui, |ui| {
        let mut toggle_pl = false;
        responsive_split_bar(
            ui,
            "ai_detect_filter_split",
            960.0,
            |ui| {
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
                    if styled_tab_button(ui, state.filter == f, &label, text_primary()).clicked() {
                        state.filter = f;
                        outcome.query_changed = true;
                    }
                }

                ui.separator();
                if prominent_search_bar(
                    ui,
                    "ai_detect_search",
                    &mut state.search,
                    "Search AI results, genre, evidence… (F3)",
                    &mut state.focus_search_requested,
                    220.0,
                    340.0,
                )
                .changed
                {
                    outcome.query_changed = true;
                }
                ui.separator();
                if ui
                    .checkbox(&mut config.continuous_autoplay, "Auto-play Next")
                    .on_hover_text(
                        "Automatically play the next track from 0:00 when the current track finishes",
                    )
                    .changed()
                {
                    outcome.config_changed = true;
                }
                let sort_lbl = format!(
                    "Sort: {} {}",
                    state.sort_col.label(),
                    if state.sort_asc { "▲" } else { "▼" }
                );
                ui.menu_button(sort_lbl, |ui| {
                    render_ai_sort_menu(ui, state);
                });
                let extra_cnt = config.visible_ai_extra_columns().len();
                let col_lbl = if extra_cnt > 0 {
                    format!("Columns (+{extra_cnt})")
                } else {
                    "Columns ▾".to_string()
                };
                ui.menu_button(col_lbl, |ui| {
                    render_ai_columns_menu(ui, config, &mut outcome);
                });
            },
            |ui| {
                if compact_vector_toggle_button(
                    ui,
                    playlist_panel_visible,
                    UiIcon::Headphones,
                    accent_cyan(),
                )
                .on_hover_text(if playlist_panel_visible {
                    "Hide Set Builder"
                } else {
                    "Open Set Builder"
                })
                .clicked()
                {
                    toggle_pl = true;
                }
            },
        );
        if toggle_pl {
            outcome.toggle_playlist_panel = true;
        }
    });

    ui.add_space(6.0);

    if sorted_rows.is_empty() {
        full_width_card(ui, |ui| {
            let msg = if counts.total == 0 {
                if model_installed {
                    "No non-zero AI detection results to review. Tracks scoring 0% AI (or ignored) are hidden automatically."
                } else {
                    "Download the ~15 KB AI Detector ONNX model above, then click '▶ Scan Tracks'."
                }
            } else {
                "No tracks match the current AI Detector filter/search."
            };
            ui.label(RichText::new(msg).color(text_muted()));
        });
        return outcome;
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

    full_width_card(ui, |ui| {
        let mut tag_ai_clicked = false;
        let mut move_ai_clicked = false;
        let mut ignore_clicked = false;
        let mut add_to_set_clicked = false;
        let mut recycle_clicked = false;
        let mut permanent_clicked = false;
        let selected_count = selected_vec.len();
        let highlight_count = state.selection.highlighted_ids.len();

        responsive_split_bar(
            ui,
            "ai_detect_batch_bar",
            980.0,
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
                        accent_cyan()
                    } else {
                        text_muted()
                    }),
                );
                if highlight_count > 0 {
                    status_pill(ui, &format!("{highlight_count} highlighted"), text_muted());
                }
                ui.label(
                    RichText::new("Tip: Shift/Ctrl+click rows, then tick one box")
                        .size(11.0)
                        .color(text_muted()),
                );
            },
            |ui| {
                ui.add_enabled_ui(any_selected && (in_place || has_output_dir), |ui| {
                    if in_place {
                        if ui
                            .button(
                                RichText::new("Tag Comment [AI?]")
                                    .strong()
                                    .color(accent_cyan()),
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
                                .color(accent_cyan()),
                        )
                        .on_hover_text("Moves selected tracks into <Output Folder>\\AI_GENERATED\\")
                        .clicked()
                    {
                        move_ai_clicked = true;
                    }
                });

                ui.add_enabled_ui(any_selected, |ui| {
                    if ui
                        .button(
                            RichText::new("+ Add to Set")
                                .strong()
                                .color(accent_emerald()),
                        )
                        .on_hover_text(format!(
                            "Append selected track(s) to current Set Builder draft \"{active_playlist_name}\" (P)"
                        ))
                        .clicked()
                    {
                        add_to_set_clicked = true;
                    }
                    if ui
                        .button(
                            RichText::new("✓ Ignore")
                                .strong()
                                .color(accent_emerald()),
                        )
                        .on_hover_text(
                            "Clear the Likely AI flag and hide selected tracks from the AI Detector panel",
                        )
                        .clicked()
                    {
                        ignore_clicked = true;
                    }
                    if ui
                        .button(RichText::new("Move Selected to Recycle Bin").color(accent_amber()))
                        .clicked()
                    {
                        recycle_clicked = true;
                    }
                    if ui
                        .button(RichText::new("Delete Permanently…").color(accent_red()))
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
        if add_to_set_clicked {
            outcome.add_to_playlist_ids = selected_vec.clone();
        }
        if ignore_clicked {
            engine.send(EngineCommand::IgnoreAiDetections {
                track_ids: selected_vec.clone(),
            });
            state.selection.clear_checked();
        }
        if recycle_clicked {
            delete_ai_tracks(
                &selected_vec,
                false,
                &sorted_rows,
                &visible_track_ids,
                state,
                config,
                audio,
                engine,
            );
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

    let visible_extra_cols: Vec<TrackMetaColumn> = config
        .visible_ai_extra_columns()
        .into_iter()
        .filter_map(TrackMetaColumn::from_library_column)
        .collect();
    let col_mask: u64 = visible_extra_cols
        .iter()
        .fold(0u32, |acc, c| acc | c.to_library_column().bit()) as u64;

    full_width_card(ui, |ui| {
        let table_avail_w = ui.available_width();
        let mut col_specs = Vec::with_capacity(7 + visible_extra_cols.len());
        col_specs.push(TableColumnSpec {
            fixed: true,
            default_w: 28.0,
            min_w: 28.0,
            flex: 0.0,
        });
        col_specs.push(TableColumnSpec {
            fixed: false,
            default_w: 290.0,
            min_w: 185.0,
            flex: 3.3,
        });
        col_specs.push(TableColumnSpec {
            fixed: false,
            default_w: 105.0,
            min_w: 70.0,
            flex: 0.9,
        });
        col_specs.push(TableColumnSpec {
            fixed: false,
            default_w: 100.0,
            min_w: 80.0,
            flex: 0.6,
        });
        col_specs.push(TableColumnSpec {
            fixed: false,
            default_w: 112.0,
            min_w: 88.0,
            flex: 0.5,
        });
        col_specs.push(TableColumnSpec {
            fixed: false,
            default_w: 245.0,
            min_w: 135.0,
            flex: 2.3,
        });
        for &mc in &visible_extra_cols {
            col_specs.push(mc.column_spec());
        }
        col_specs.push(TableColumnSpec {
            fixed: false,
            default_w: 205.0,
            min_w: 170.0,
            flex: 0.6,
        });
        let (fitted, reset_cols) =
            adaptive_table_prepare(ui, "ai_detect_adaptive_cols", col_mask, &col_specs, table_avail_w);
        let mut actual_widths: Vec<f32> = Vec::new();

        ScrollArea::horizontal()
            .id_salt("ai_detect_table_hscroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut table = TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .sense(egui::Sense::click())
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
                for (idx, spec) in col_specs.iter().enumerate() {
                    let col_spec = if spec.fixed {
                        Column::exact(spec.default_w)
                    } else {
                        Column::initial(fitted[idx]).at_least(spec.min_w)
                    };
                    table = table.column(col_spec);
                }
                if reset_cols {
                    table.reset();
                }
                if let Some(scroll_idx) = state.pending_scroll_row.take() {
                    table = table.scroll_to_row(scroll_idx, None);
                }
                let row_font = list_text_size();
                let sub_font = list_text_secondary_size();
                let header_h = list_header_height();
                let row_h = list_row_height(30.0);
                table
            .header(header_h, |mut header| {
                header.col(|ui| {
                    let mut hdr_checked = all_selected;
                    let resp = ui.checkbox(&mut hdr_checked, "");
                    if resp.changed() {
                        if hdr_checked {
                            state.selection.select_all_checked(&visible_track_ids);
                        } else {
                            state.selection.clear_checked();
                        }
                    }
                    resp.context_menu(|ui| {
                        render_ai_header_menu(ui, config, state, &mut outcome, None, None);
                    });
                });
                header.col(|ui| {
                    render_ai_sort_header(
                        ui,
                        config,
                        state,
                        &mut outcome,
                        AiSortColumn::Track,
                        None,
                        "Track (click to play / stop)",
                    );
                });
                header.col(|ui| {
                    render_ai_sort_header(
                        ui,
                        config,
                        state,
                        &mut outcome,
                        AiSortColumn::Genre,
                        None,
                        "Genre",
                    );
                });
                header.col(|ui| {
                    render_ai_sort_header(
                        ui,
                        config,
                        state,
                        &mut outcome,
                        AiSortColumn::Verdict,
                        None,
                        "Verdict",
                    );
                });
                header.col(|ui| {
                    render_ai_sort_header(
                        ui,
                        config,
                        state,
                        &mut outcome,
                        AiSortColumn::AiScore,
                        None,
                        "AI Score",
                    );
                });
                header.col(|ui| {
                    let resp = ui
                        .add(egui::Label::new(RichText::new("Evidence & Tag Hints").strong()).sense(egui::Sense::click()));
                    resp.context_menu(|ui| {
                        render_ai_header_menu(ui, config, state, &mut outcome, None, None);
                    });
                });
                for &mc in &visible_extra_cols {
                    header.col(|ui| {
                        render_ai_sort_header(
                            ui,
                            config,
                            state,
                            &mut outcome,
                            AiSortColumn::Meta(mc),
                            Some(mc),
                            mc.label(),
                        );
                    });
                }
                header.col(|ui| {
                    let resp = ui
                        .add(egui::Label::new(RichText::new("Actions").strong()).sense(egui::Sense::click()));
                    resp.context_menu(|ui| {
                        render_ai_header_menu(ui, config, state, &mut outcome, None, None);
                    });
                });
            })
            .body(|body| {
                actual_widths = body.widths().to_vec();
                body.rows(row_h, sorted_rows.len(), |mut row| {
                    let r = sorted_rows[row.index()];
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
                                    .size(row_font)
                                    .strong()
                                    .color(accent_emerald())
                            } else {
                                RichText::new(&label).size(row_font).color(text_primary())
                            };
                            let resp = ui
                                .add(
                                    egui::Label::new(track_text)
                                        .sense(egui::Sense::click_and_drag()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if is_playing_row {
                                    format!(
                                        "Click to stop • Drag to Set Builder • Shift/Ctrl+click to select • {}",
                                        r.file_path
                                    )
                                } else {
                                    format!(
                                        "Click to play • Drag to Set Builder • Shift/Ctrl+click to select • {}",
                                        r.file_path
                                    )
                                });
                            if resp.drag_started() {
                                let drag_ids = if state.selection.is_checked(r.track_id)
                                    && state.selection.checked_ids.len() > 1
                                {
                                    visible_track_ids
                                        .iter()
                                        .copied()
                                        .filter(|id| state.selection.is_checked(*id))
                                        .collect()
                                } else if state.selection.is_highlighted(r.track_id)
                                    && state.selection.highlighted_ids.len() > 1
                                {
                                    visible_track_ids
                                        .iter()
                                        .copied()
                                        .filter(|id| state.selection.is_highlighted(*id))
                                        .collect()
                                } else {
                                    vec![r.track_id]
                                };
                                start_track_drag(ui.ctx(), drag_ids, &label);
                            }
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
                                        sync_playback_queue = true;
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
                                    config,
                                    active_playlist_name,
                                    &sorted_rows,
                                    &visible_track_ids,
                                    state,
                                    audio,
                                    engine,
                                    &mut outcome,
                                );
                            });

                            if is_playing_row
                                && render_inline_scrubber(ui, ("ai_scrub", r.track_id), 150.0, audio)
                            {
                                row_click_handled = true;
                            }
                        });
                    });

                    row.col(|ui| {
                        let col = if r.genre.eq_ignore_ascii_case("AI_GENERATED") {
                            accent_red()
                        } else {
                            accent_cyan()
                        };
                        ui.label(
                            RichText::new(&r.genre)
                                .size(row_font)
                                .strong()
                                .color(col),
                        );
                    });

                    row.col(|ui| {
                        let (lbl, col) = match r.verdict {
                            AiVerdict::LikelyAi => ("Likely AI", accent_red()),
                            AiVerdict::Uncertain => ("Uncertain", accent_amber()),
                            AiVerdict::LikelyHuman => ("Likely Human", accent_emerald()),
                        };
                        status_pill(ui, lbl, col);
                    });

                    row.col(|ui| {
                        let score_color = match r.verdict {
                            AiVerdict::LikelyAi => accent_red(),
                            AiVerdict::Uncertain => accent_amber(),
                            AiVerdict::LikelyHuman => accent_emerald(),
                        };
                        ui.add_sized(
                            [98.0, 16.0],
                            ProgressBar::new(r.ai_probability)
                                .fill(score_color)
                                .text(format!("{:.1}%", r.ai_probability * 100.0)),
                        );
                    });

                    row.col(|ui| {
                        ui.label(
                            RichText::new(&r.evidence)
                                .size(sub_font)
                                .color(text_muted()),
                        )
                        .on_hover_text(&r.evidence);
                    });

                    if !visible_extra_cols.is_empty() {
                        let meta = TrackMetaView::from_ai(r);
                        for &mc in &visible_extra_cols {
                            row.col(|ui| {
                                render_meta_cell(
                                    ui, &meta, mc, in_place, None, row_font, sub_font,
                                );
                            });
                        }
                    }

                    row.col(|ui| {
                        let already_ai_folder = r.genre.eq_ignore_ascii_case("AI_GENERATED");
                        if in_place && r.status != TrackStatus::Dupe {
                            if ui
                                .small_button("Tag [AI?]")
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
                            status_pill(ui, "In AI_GENERATED", accent_red());
                        }
                        if ui
                            .small_button(RichText::new("✓ Ignore").color(accent_emerald()))
                            .on_hover_text("Mark not AI and hide from AI Detector panel")
                            .clicked()
                        {
                            engine.send(EngineCommand::IgnoreAiDetections {
                                track_ids: vec![r.track_id],
                            });
                            state.selection.checked_ids.remove(&r.track_id);
                            row_click_handled = true;
                        }
                        if let Some(parent) = Path::new(&r.file_path).parent() {
                            if ui_icon_button(ui, UiIcon::OpenFolder, egui::Vec2::splat(20.0), text_muted())
                                .on_hover_text("Open folder")
                                .clicked()
                            {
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
                            config,
                            active_playlist_name,
                            &sorted_rows,
                            &visible_track_ids,
                            state,
                            audio,
                            engine,
                            &mut outcome,
                        );
                    });
                });
            });
        });
        adaptive_table_record_widths(
            ui,
            "ai_detect_adaptive_cols",
            col_mask,
            &col_specs,
            &actual_widths,
            reset_cols,
        );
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
                    .color(accent_red()),
                );
                ui.label(
                    RichText::new(
                        "These files will bypass the Windows Recycle Bin and cannot be recovered.",
                    )
                    .size(12.0)
                    .color(text_muted()),
                );
                ui.add_space(6.0);
                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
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
                                    .color(text_muted()),
                            );
                        }
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Yes, Delete Permanently").color(accent_red()))
                        .clicked()
                    {
                        delete_ai_tracks(
                            &ids,
                            true,
                            &sorted_rows,
                            &visible_track_ids,
                            state,
                            config,
                            audio,
                            engine,
                        );
                        state.confirm_permanent_ids = None;
                    }
                    if ui.button("Cancel").clicked() {
                        state.confirm_permanent_ids = None;
                    }
                });
            });
    }

    if sync_playback_queue {
        let q = sorted_rows
            .iter()
            .map(|r| {
                PlaybackQueueItem::new(
                    r.track_id,
                    std::path::PathBuf::from(&r.file_path),
                    r.duration_secs,
                )
            })
            .collect();
        audio.set_playback_queue(PlaybackSource::AiDetector, q);
    }

    outcome
}

fn row_display_label(r: &AiDetectionRow) -> String {
    match (&r.artist, &r.title) {
        (Some(a), Some(t)) => format!("{a} - {t}"),
        _ => r.file_name.clone(),
    }
}

fn verdict_rank(v: AiVerdict) -> u8 {
    match v {
        AiVerdict::LikelyHuman => 0,
        AiVerdict::Uncertain => 1,
        AiVerdict::LikelyAi => 2,
    }
}

fn compare_ai_rows(
    a: &AiDetectionRow,
    b: &AiDetectionRow,
    col: AiSortColumn,
    asc: bool,
) -> Ordering {
    if let AiSortColumn::Meta(mc) = col {
        return compare_meta_column(
            &TrackMetaView::from_ai(a),
            &TrackMetaView::from_ai(b),
            mc,
            asc,
        )
        .then_with(|| b.track_id.cmp(&a.track_id));
    }
    let ord = match col {
        AiSortColumn::Track => row_display_label(a)
            .to_lowercase()
            .cmp(&row_display_label(b).to_lowercase()),
        AiSortColumn::Genre => a
            .genre
            .to_lowercase()
            .cmp(&b.genre.to_lowercase())
            .then_with(|| a.ai_probability.total_cmp(&b.ai_probability)),
        AiSortColumn::Verdict => verdict_rank(a.verdict)
            .cmp(&verdict_rank(b.verdict))
            .then_with(|| a.ai_probability.total_cmp(&b.ai_probability)),
        AiSortColumn::AiScore => a.ai_probability.total_cmp(&b.ai_probability),
        AiSortColumn::Meta(_) => unreachable!(),
    };
    let ordered = if asc { ord } else { ord.reverse() };
    ordered.then_with(|| b.track_id.cmp(&a.track_id))
}

fn render_ai_sort_header(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut AiDetectViewState,
    outcome: &mut AiDetectRenderOutcome,
    col: AiSortColumn,
    clicked_meta: Option<TrackMetaColumn>,
    label: &str,
) {
    let active = state.sort_col == col;
    let arrow = if active {
        if state.sort_asc {
            " ▲"
        } else {
            " ▼"
        }
    } else {
        ""
    };
    let text = if active {
        RichText::new(format!("{label}{arrow}"))
            .strong()
            .color(accent_cyan())
    } else {
        RichText::new(label).strong().color(text_primary())
    };

    let tip = "Click to sort • Right-click for Sort & Columns";
    let lbl_resp = ui
        .add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut toggle = lbl_resp.clicked();
    lbl_resp.context_menu(|ui| {
        render_ai_header_menu(ui, config, state, outcome, Some(col), clicked_meta);
    });

    let rem = ui.available_size();
    if rem.x > 1.0 && rem.y > 1.0 {
        let fill_resp = ui
            .allocate_response(rem, egui::Sense::click())
            .on_hover_text(tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if fill_resp.clicked() {
            toggle = true;
        }
        fill_resp.context_menu(|ui| {
            render_ai_header_menu(ui, config, state, outcome, Some(col), clicked_meta);
        });
    }

    if toggle {
        if state.sort_col == col {
            state.sort_asc = !state.sort_asc;
        } else {
            state.sort_col = col;
            state.sort_asc = col.default_asc();
        }
    }
}

fn render_ai_header_menu(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut AiDetectViewState,
    outcome: &mut AiDetectRenderOutcome,
    clicked_sort: Option<AiSortColumn>,
    clicked_meta: Option<TrackMetaColumn>,
) {
    if let Some(sc) = clicked_sort {
        if ui.button("Sort Ascending").clicked() {
            state.sort_col = sc;
            state.sort_asc = true;
            ui.close_menu();
        }
        if ui.button("Sort Descending").clicked() {
            state.sort_col = sc;
            state.sort_asc = false;
            ui.close_menu();
        }
        ui.separator();
    }

    if let Some(mc) = clicked_meta {
        if ui.button(format!("Hide \"{}\"", mc.label())).clicked() {
            config.set_ai_extra_column_visible(mc.to_library_column(), false);
            outcome.config_changed = true;
            ui.close_menu();
        }
        ui.separator();
    }

    render_ai_columns_menu(ui, config, outcome);
}

fn render_ai_columns_menu(
    ui: &mut Ui,
    config: &mut AppConfig,
    outcome: &mut AiDetectRenderOutcome,
) {
    ui.label(
        RichText::new("Extra Metadata Columns")
            .strong()
            .size(11.5)
            .color(text_muted()),
    );
    for &lc in EXTRA_METADATA_COLUMNS {
        let mut visible = config.is_ai_extra_column_visible(lc);
        if ui.checkbox(&mut visible, lc.label()).changed() {
            config.set_ai_extra_column_visible(lc, visible);
            outcome.config_changed = true;
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Show All").clicked() {
            config.show_all_ai_extra_columns();
            outcome.config_changed = true;
        }
        if ui.button("Default").clicked() {
            config.reset_ai_extra_columns();
            outcome.config_changed = true;
            ui.close_menu();
        }
    });
}

fn render_ai_sort_menu(ui: &mut Ui, state: &mut AiDetectViewState) {
    ui.label(
        RichText::new("Sort AI Detector Tracks By")
            .strong()
            .size(11.5)
            .color(text_muted()),
    );
    let mut items: Vec<AiSortColumn> = vec![
        AiSortColumn::Track,
        AiSortColumn::Genre,
        AiSortColumn::Verdict,
        AiSortColumn::AiScore,
    ];
    for &mc in TrackMetaColumn::ALL {
        items.push(AiSortColumn::Meta(mc));
    }
    for col in items {
        let active = state.sort_col == col;
        let arrow = if active {
            if state.sort_asc { " ▲" } else { " ▼" }
        } else {
            ""
        };
        let label = format!("{}{arrow}", col.label());
        if ui.selectable_label(active, label).clicked() {
            if active {
                state.sort_asc = !state.sort_asc;
            } else {
                state.sort_col = col;
                state.sort_asc = col.default_asc();
            }
            ui.close_menu();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_ai_row_context_menu(
    ui: &mut Ui,
    r: &AiDetectionRow,
    has_output_dir: bool,
    in_place: bool,
    config: &AppConfig,
    active_playlist_name: &str,
    sorted_rows: &[&AiDetectionRow],
    visible_track_ids: &[i64],
    state: &mut AiDetectViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut AiDetectRenderOutcome,
) {
    let needle_drop_25 = config.needle_drop_preview;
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
            "Stop Preview"
        } else {
            "Play Preview"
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

    if ui
        .button(format!("Add to Set ({active_playlist_name}) (P)"))
        .clicked()
    {
        outcome.add_to_playlist_ids = target_ids.clone();
        ui.close_menu();
    }

    if in_place {
        if ui.button("Tag Comment [AI?]").clicked() {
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
        && ui.button("Move to AI_GENERATED").clicked()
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
    let loops_lbl = if in_place {
        "Tag as LOOPS"
    } else {
        "Move to LOOPS"
    };
    if (in_place || has_output_dir)
        && !r.genre.eq_ignore_ascii_case("LOOPS")
        && ui.button(loops_lbl).clicked()
    {
        if let Some(playing_id) = audio.current_track_id() {
            if target_ids.contains(&playing_id) {
                audio.stop();
            }
        }
        engine.send(EngineCommand::MoveTracksToLoops {
            track_ids: target_ids.clone(),
        });
        for id in &target_ids {
            state.selection.checked_ids.remove(id);
        }
        ui.close_menu();
    }
    if ui.button("Ignore (Not AI)").clicked() {
        engine.send(EngineCommand::IgnoreAiDetections {
            track_ids: target_ids.clone(),
        });
        for id in &target_ids {
            state.selection.checked_ids.remove(id);
        }
        ui.close_menu();
    }

    if let Some(parent) = Path::new(&r.file_path).parent() {
        if ui.button("Show in Explorer").clicked() {
            open_in_explorer(parent);
            ui.close_menu();
        }
    }
    if ui.button("Copy File Path").clicked() {
        ui.ctx().copy_text(r.file_path.clone());
        ui.close_menu();
    }
    ui.separator();
    if ui.button("Move to Recycle Bin").clicked() {
        delete_ai_tracks(
            &target_ids,
            false,
            sorted_rows,
            visible_track_ids,
            state,
            config,
            audio,
            engine,
        );
        ui.close_menu();
    }
    if ui
        .button(RichText::new("Delete Permanently…").color(accent_red()))
        .clicked()
    {
        state.confirm_permanent_ids = Some(target_ids);
        ui.close_menu();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, name: &str, genre: &str, verdict: AiVerdict, prob: f32) -> AiDetectionRow {
        AiDetectionRow {
            id,
            track_id: id,
            file_path: format!("C:\\Music\\{name}"),
            file_name: name.to_string(),
            extension: "mp3".to_string(),
            artist: None,
            title: None,
            album: None,
            bpm: Some(128.0),
            duration_secs: Some(120.0),
            comment: None,
            musical_key: None,
            file_size: 1024,
            genre: genre.to_string(),
            genre_source: "tag".to_string(),
            status: TrackStatus::Sorted,
            processed_at: String::new(),
            ai_probability: prob,
            verdict,
            evidence: String::new(),
            tag_hint: None,
            analyzer_model: "mock".to_string(),
            analyzed_at: String::new(),
        }
    }

    #[test]
    fn compare_ai_rows_sorts_by_track_genre_verdict_and_score() {
        let a = row(1, "Alpha.mp3", "Techno", AiVerdict::LikelyAi, 0.92);
        let b = row(2, "Beta.mp3", "House", AiVerdict::Uncertain, 0.55);
        let c = row(3, "Gamma.mp3", "Ambient", AiVerdict::LikelyHuman, 0.12);

        let mut list = [&c, &b, &a];
        list.sort_by(|x, y| compare_ai_rows(x, y, AiSortColumn::Track, true));
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![1, 2, 3]);

        list.sort_by(|x, y| compare_ai_rows(x, y, AiSortColumn::Genre, true));
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![3, 2, 1]);

        list.sort_by(|x, y| compare_ai_rows(x, y, AiSortColumn::Verdict, false));
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![1, 2, 3]);

        list.sort_by(|x, y| compare_ai_rows(x, y, AiSortColumn::AiScore, true));
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![3, 2, 1]);
    }

    #[test]
    fn compare_ai_rows_supports_all_library_metadata_columns() {
        let mut a = row(1, "Alpha.mp3", "Techno", AiVerdict::LikelyAi, 0.9);
        a.bpm = Some(138.0);
        a.musical_key = Some("6A".to_string());
        a.extension = "wav".to_string();
        a.album = Some("Nightclub LP".to_string());
        a.file_size = 40_000;
        a.status = TrackStatus::Dupe;

        let mut b = row(2, "Beta.mp3", "House", AiVerdict::Uncertain, 0.5);
        b.bpm = Some(122.0);
        b.musical_key = Some("10B".to_string());
        b.extension = "mp3".to_string();
        b.album = Some("Daybreak EP".to_string());
        b.file_size = 8_000;
        b.status = TrackStatus::Sorted;

        let mut c = row(3, "Gamma.mp3", "Dub", AiVerdict::LikelyHuman, 0.1);
        c.bpm = None;
        c.musical_key = None;
        c.extension = "flac".to_string();
        c.album = None;
        c.file_size = 80_000;
        c.status = TrackStatus::Unknown;

        let mut list = [&a, &c, &b];
        list.sort_by(|x, y| compare_ai_rows(x, y, AiSortColumn::Meta(TrackMetaColumn::Bpm), true));
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![2, 1, 3]);

        list.sort_by(|x, y| compare_ai_rows(x, y, AiSortColumn::Meta(TrackMetaColumn::Album), true));
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![2, 1, 3]);

        list.sort_by(|x, y| compare_ai_rows(x, y, AiSortColumn::Meta(TrackMetaColumn::Size), false));
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![3, 1, 2]);

        list.sort_by(|x, y| {
            compare_ai_rows(x, y, AiSortColumn::Meta(TrackMetaColumn::Status), true)
        });
        assert_eq!(list.iter().map(|r| r.track_id).collect::<Vec<_>>(), vec![2, 3, 1]);
    }
}
