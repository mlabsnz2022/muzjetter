use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::Path;

use egui::{Color32, Margin, Pos2, ProgressBar, RichText, Rounding, ScrollArea, Stroke, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    AppConfig, EngineCommand, EngineHandle, GenreCount, GenreEngine, PlaylistSummary,
    ReGenreCounts, ReGenreDecision, ReGenreProposalRow, ReGenreScope,
};

use crate::audio::{render_inline_scrubber, AudioPlayer, PlaybackQueueItem, PlaybackSource};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_pink, accent_purple,
    adaptive_table_prepare, adaptive_table_record_widths, bg_elevated, bg_surface, border_subtle,
    full_width_card, list_header_height, list_text_secondary_size, list_text_size,
    list_two_line_row_height, prominent_search_bar, responsive_split_bar, status_pill,
    styled_tab_button, text_muted, text_primary, toolbar_wrapped, TableColumnSpec,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::library::{render_shared_tag_editor_modal, TagEditorState};
use crate::views::selection::MultiSelectState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReGenreSortColumn {
    Track,
    CurrentGenre,
    ProposedGenre,
    Confidence,
    Decision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReGenreFilter {
    #[default]
    Pending,
    Approved,
    Kept,
    Applied,
    Matched,
}

impl ReGenreFilter {
    pub fn as_db_filter(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Approved => "Approved",
            Self::Kept => "Kept",
            Self::Applied => "Applied",
            Self::Matched => "Matched",
        }
    }
}

pub struct ReGenreContextMenu {
    pub pos: Pos2,
    pub target_track_ids: Vec<i64>,
    pub target_proposal_ids: Vec<i64>,
    pub primary_track_id: i64,
    pub primary_label: String,
    pub primary_path: String,
    pub primary_duration: Option<f64>,
    pub primary_proposed_genre: String,
    pub primary_runner_ups: Vec<(String, f32)>,
    pub playlist_picker_open: bool,
    pub playlist_search: String,
    pub playlist_search_just_opened: bool,
    pub just_opened: bool,
}

pub struct ReGenreViewState {
    pub scope: ReGenreScope,
    pub min_confidence: f32,
    pub force_reanalyze: bool,
    pub filter: ReGenreFilter,
    pub sort_col: Option<ReGenreSortColumn>,
    pub sort_asc: bool,
    pub search: String,
    pub focus_search_requested: bool,
    pub selection: MultiSelectState,
    pub pending_scroll_row: Option<usize>,
    pub pending_autoplay_focus_id: Option<i64>,
    pub show_shortcuts_help: bool,
    pub override_target_proposal_ids: Vec<i64>,
    pub override_genre_input: String,
    pub override_just_opened: bool,
    pub context_menu: Option<ReGenreContextMenu>,
    pub tag_editor: Option<TagEditorState>,
}

impl Default for ReGenreViewState {
    fn default() -> Self {
        Self {
            scope: ReGenreScope::AllLibrary,
            min_confidence: 0.30,
            force_reanalyze: false,
            filter: ReGenreFilter::Pending,
            sort_col: None,
            sort_asc: true,
            search: String::new(),
            focus_search_requested: false,
            selection: MultiSelectState::default(),
            pending_scroll_row: None,
            pending_autoplay_focus_id: None,
            show_shortcuts_help: false,
            override_target_proposal_ids: Vec::new(),
            override_genre_input: String::new(),
            override_just_opened: false,
            context_menu: None,
            tag_editor: None,
        }
    }
}

fn regene_track_display_label(p: &ReGenreProposalRow) -> String {
    match (&p.artist, &p.title) {
        (Some(a), Some(title)) if !a.trim().is_empty() && !title.trim().is_empty() => {
            format!("{} - {}", a.trim(), title.trim())
        }
        _ => p.file_name.clone(),
    }
}

fn regene_proposed_sort_key(p: &ReGenreProposalRow) -> &str {
    match &p.decision {
        ReGenreDecision::Overridden(c) => c.as_str(),
        _ => p.proposed_genre.as_str(),
    }
}

fn regene_decision_rank(decision: &ReGenreDecision) -> (u8, &str) {
    match decision {
        ReGenreDecision::Pending => (0, ""),
        ReGenreDecision::Approved => (1, ""),
        ReGenreDecision::Overridden(custom) => (2, custom.as_str()),
        ReGenreDecision::KeptOriginal => (3, ""),
        ReGenreDecision::Applied => (4, ""),
        ReGenreDecision::Matched => (5, ""),
    }
}

fn compare_f32_nan_last(a: f32, b: f32, asc: bool) -> Ordering {
    let valid_a = a.is_finite();
    let valid_b = b.is_finite();
    match (valid_a, valid_b) {
        (true, true) => {
            let o = a.total_cmp(&b);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => Ordering::Equal,
    }
}

pub fn compare_regene_proposals(
    a: &ReGenreProposalRow,
    b: &ReGenreProposalRow,
    col: ReGenreSortColumn,
    asc: bool,
) -> Ordering {
    let ord = match col {
        ReGenreSortColumn::Track => {
            let o = regene_track_display_label(a)
                .to_lowercase()
                .cmp(&regene_track_display_label(b).to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        ReGenreSortColumn::CurrentGenre => {
            let o = a
                .current_genre
                .to_lowercase()
                .cmp(&b.current_genre.to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        ReGenreSortColumn::ProposedGenre => {
            let o = regene_proposed_sort_key(a)
                .to_lowercase()
                .cmp(&regene_proposed_sort_key(b).to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        ReGenreSortColumn::Confidence => compare_f32_nan_last(a.confidence, b.confidence, asc),
        ReGenreSortColumn::Decision => {
            let (ra, ca) = regene_decision_rank(&a.decision);
            let (rb, cb) = regene_decision_rank(&b.decision);
            let o = ra.cmp(&rb).then_with(|| ca.to_lowercase().cmp(&cb.to_lowercase()));
            if asc {
                o
            } else {
                o.reverse()
            }
        }
    };
    ord.then_with(|| b.confidence.total_cmp(&a.confidence))
        .then_with(|| b.id.cmp(&a.id))
}

fn render_regene_sort_header(
    ui: &mut Ui,
    state: &mut ReGenreViewState,
    col: ReGenreSortColumn,
    label: &str,
) {
    let is_active = state.sort_col == Some(col);
    let text = if is_active {
        let arrow = if state.sort_asc { " ▲" } else { " ▼" };
        RichText::new(format!("{label}{arrow}"))
            .strong()
            .color(accent_cyan())
    } else {
        RichText::new(label).strong().color(text_primary())
    };

    let hover_tip = "Click to sort ascending/descending • Right-click to clear sort";
    let lbl_resp = ui
        .add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover_tip);

    let mut toggle_sort = lbl_resp.clicked();
    lbl_resp.context_menu(|ui| {
        if ui.button("Sort Ascending").clicked() {
            state.sort_col = Some(col);
            state.sort_asc = true;
            ui.close_menu();
        }
        if ui.button("Sort Descending").clicked() {
            state.sort_col = Some(col);
            state.sort_asc = false;
            ui.close_menu();
        }
        if state.sort_col.is_some() && ui.button("Clear Sort").clicked() {
            state.sort_col = None;
            ui.close_menu();
        }
    });

    let rem = ui.available_size();
    if rem.x > 1.0 && rem.y > 1.0 {
        let fill_resp = ui
            .allocate_response(rem, egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover_tip);
        if fill_resp.clicked() {
            toggle_sort = true;
        }
        fill_resp.context_menu(|ui| {
            if ui.button("Sort Ascending").clicked() {
                state.sort_col = Some(col);
                state.sort_asc = true;
                ui.close_menu();
            }
            if ui.button("Sort Descending").clicked() {
                state.sort_col = Some(col);
                state.sort_asc = false;
                ui.close_menu();
            }
            if state.sort_col.is_some() && ui.button("Clear Sort").clicked() {
                state.sort_col = None;
                ui.close_menu();
            }
        });
    }

    if toggle_sort {
        if state.sort_col == Some(col) {
            state.sort_asc = !state.sort_asc;
        } else {
            state.sort_col = Some(col);
            state.sort_asc = true;
        }
    }
}

#[derive(Default)]
pub struct ReGenreRenderOutcome {
    pub filter_changed: bool,
    pub config_changed: bool,
    pub add_to_playlist_ids: Vec<i64>,
    pub add_to_existing_playlist: Option<(i64, String, Vec<i64>)>,
    pub create_playlist_with_tracks: Option<(String, Vec<i64>)>,
    pub edit_tags_track_ids: Vec<i64>,
    pub analyze_ai_track_ids: Vec<i64>,
}

fn selected_or_focused_track_ids(
    visible_track_ids: &[i64],
    selection: &MultiSelectState,
) -> Vec<i64> {
    if !selection.checked_ids.is_empty() {
        visible_track_ids
            .iter()
            .copied()
            .filter(|id| selection.is_checked(*id))
            .collect()
    } else if !selection.highlighted_ids.is_empty() {
        visible_track_ids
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

fn resolve_decision_target_proposals<'a>(
    filtered_proposals: &[&'a ReGenreProposalRow],
    visible_track_ids: &[i64],
    selection: &MultiSelectState,
    playing_track_id: Option<i64>,
) -> Vec<&'a ReGenreProposalRow> {
    if let Some(pid) = playing_track_id {
        if let Some(playing_row) = filtered_proposals.iter().copied().find(|p| {
            p.track_id == pid
                && !matches!(p.decision, ReGenreDecision::Applied | ReGenreDecision::Matched)
        }) {
            return vec![playing_row];
        }
    }

    let targets = selected_or_focused_track_ids(visible_track_ids, selection);
    filtered_proposals
        .iter()
        .copied()
        .filter(|p| {
            targets.contains(&p.track_id)
                && !matches!(p.decision, ReGenreDecision::Applied | ReGenreDecision::Matched)
        })
        .collect()
}

fn advance_play_after_regene_decision(
    acted_proposal_ids: &[i64],
    filtered_proposals: &[&ReGenreProposalRow],
    visible_track_ids: &[i64],
    state: &mut ReGenreViewState,
    config: &AppConfig,
    audio: &mut AudioPlayer,
) {
    if !config.regene_auto_advance_play || acted_proposal_ids.is_empty() {
        return;
    }

    let Some(last_idx) = filtered_proposals
        .iter()
        .rposition(|p| acted_proposal_ids.contains(&p.id))
    else {
        return;
    };

    if let Some((next_idx, next_row)) = filtered_proposals
        .iter()
        .enumerate()
        .skip(last_idx + 1)
        .find(|(_, p)| !acted_proposal_ids.contains(&p.id))
    {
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
    } else if let Some(playing_id) = audio.current_track_id() {
        let playing_was_acted = filtered_proposals
            .iter()
            .any(|p| p.track_id == playing_id && acted_proposal_ids.contains(&p.id));
        if playing_was_acted {
            audio.stop();
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_regene_tab(
    ui: &mut Ui,
    config: &mut AppConfig,
    model_installed: bool,
    is_busy: bool,
    is_analyzing_audio: bool,
    counts: &ReGenreCounts,
    proposals: &[ReGenreProposalRow],
    library_genres: &[GenreCount],
    playlists: &[PlaylistSummary],
    active_playlist_name: &str,
    state: &mut ReGenreViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> ReGenreRenderOutcome {
    let mut outcome = ReGenreRenderOutcome::default();
    let in_place = config.is_in_place_mode();

    // 1. Model & Analysis Control Card
    full_width_card(ui, |ui| {
        let mut download_clicked = false;
        let mut analyze_clicked = false;

        responsive_split_bar(
            ui,
            "regene_header_bar",
            840.0,
            |ui| {
                ui.label(
                    RichText::new("Re-genre Lab")
                        .size(17.0)
                        .strong()
                        .color(text_primary()),
                );
                if in_place {
                    status_pill(ui, "🔒 In-Place: Files stay in place", accent_emerald());
                }
                if model_installed {
                    status_pill(ui, "✓ Discogs-EffNet400 Ready (Local ONNX)", accent_emerald());
                } else {
                    status_pill(ui, "Model Not Downloaded (~18 MB)", accent_amber());
                }
            },
            |ui| {
                if !model_installed {
                    ui.add_enabled_ui(!is_busy, |ui| {
                        if ui
                            .button(
                                RichText::new("⬇ Download Discogs-EffNet Model (~18 MB)")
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
                                RichText::new("▶ Analyze Tracks")
                                    .strong()
                                    .color(accent_emerald()),
                            )
                            .clicked()
                        {
                            analyze_clicked = true;
                        }
                    });
                }
            },
        );

        if download_clicked {
            engine.send(EngineCommand::DownloadReGenreModel);
        }
        if analyze_clicked {
            engine.send(EngineCommand::RunReGenreAnalysis {
                scope: state.scope.clone(),
                min_confidence: state.min_confidence,
                force_reanalyze: state.force_reanalyze,
            });
        }

        ui.add_space(4.0);
        if !model_installed {
            ui.label(
                RichText::new(
                    "Re-genre Lab analyzes your MP3/WAV/FLAC/AIFF/M4A audio locally using Essentia's Discogs-EffNet400 neural classifier (400 music styles, pure Rust, zero cloud uploads). Download the model once to enable audio analysis.",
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
                    ReGenreScope::Genre(g) => format!("Genre: {g}"),
                    ReGenreScope::TrackIds(ids) => format!("{} Selected Track(s)", ids.len()),
                };
                ui.label(RichText::new("Scope:").color(text_muted()));
                egui::ComboBox::from_id_salt("regene_scope_combo")
                    .selected_text(scope_text)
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
                        for g in library_genres {
                            ui.selectable_value(
                                &mut state.scope,
                                ReGenreScope::Genre(g.genre.clone()),
                                format!("Genre: {} ({})", g.genre, g.count),
                            );
                        }
                    });

                ui.separator();

                ui.label(RichText::new("Min confidence:").color(text_muted()));
                let mut pct = (state.min_confidence * 100.0).round();
                if ui
                    .add(egui::Slider::new(&mut pct, 10.0..=95.0).suffix("%"))
                    .changed()
                {
                    state.min_confidence = (pct / 100.0).clamp(0.05, 0.99);
                }

                ui.separator();

                ui.checkbox(&mut state.force_reanalyze, "Re-analyze already checked")
                    .on_hover_text("Include tracks that were already analyzed in earlier passes");
            });
        }
    });

    ui.add_space(6.0);

    // 2. Review Filter Tabs & Bulk Action Bar
    full_width_card(ui, |ui| {
        let mut apply_clicked = false;
        let mut keep_all_clicked = false;
        let mut approve_all_clicked = false;
        let mut approve_50_clicked = false;
        let is_pending_tab = state.filter == ReGenreFilter::Pending;

        responsive_split_bar(
            ui,
            "regene_filter_bar",
            940.0,
            |ui| {
                for (label, f) in [
                    (format!("Pending ({})", counts.pending), ReGenreFilter::Pending),
                    (format!("Approved ({})", counts.approved), ReGenreFilter::Approved),
                    (format!("Kept ({})", counts.kept), ReGenreFilter::Kept),
                    (format!("Applied ({})", counts.applied), ReGenreFilter::Applied),
                    (format!("Matched ({})", counts.matched), ReGenreFilter::Matched),
                ] {
                    if styled_tab_button(ui, state.filter == f, &label, text_primary()).clicked() {
                        state.filter = f;
                        outcome.filter_changed = true;
                    }
                }
            },
            |ui| {
                if is_pending_tab && counts.pending > 0 {
                    if ui.small_button("Approve ≥ 50%").clicked() {
                        approve_50_clicked = true;
                    }
                    if ui.small_button("Approve All Pending").clicked() {
                        approve_all_clicked = true;
                    }
                    if ui.small_button("Keep All Pending").clicked() {
                        keep_all_clicked = true;
                    }
                }

                ui.add_enabled_ui(
                    !is_analyzing_audio
                        && counts.approved > 0
                        && (in_place || config.output_dir.is_some()),
                    |ui| {
                        let apply_lbl = if in_place {
                            format!("✓ Write Approved Tags In-Place ({})", counts.approved)
                        } else {
                            format!("✓ Apply Approved Changes ({})", counts.approved)
                        };
                        let apply_tip = if is_analyzing_audio {
                            "Wait for audio analysis to finish before applying tag writes/file moves"
                        } else if in_place {
                            "Writes approved genre tags directly into your audio files without moving or renaming any files"
                        } else {
                            "Rewrites embedded audio genre tags and moves approved tracks to their new genre folders"
                        };
                        if ui
                            .button(RichText::new(apply_lbl).strong().color(accent_emerald()))
                            .on_hover_text(apply_tip)
                            .clicked()
                        {
                            apply_clicked = true;
                        }
                    },
                );
            },
        );

        if keep_all_clicked {
            engine.send(EngineCommand::BulkSetReGenreDecision {
                min_confidence: None,
                decision: ReGenreDecision::KeptOriginal,
            });
        }
        if approve_all_clicked {
            engine.send(EngineCommand::BulkSetReGenreDecision {
                min_confidence: None,
                decision: ReGenreDecision::Approved,
            });
        }
        if approve_50_clicked {
            engine.send(EngineCommand::BulkSetReGenreDecision {
                min_confidence: Some(0.50),
                decision: ReGenreDecision::Approved,
            });
        }
        if apply_clicked {
            // Stop playback in case any approved file is currently open by AudioPlayer
            audio.stop();
            engine.send(EngineCommand::ApplyApprovedReGenre);
        }

        ui.add_space(5.0);
        toolbar_wrapped(ui, |ui| {
            prominent_search_bar(
                ui,
                "regene_search",
                &mut state.search,
                "Search proposals by track, artist, title or genre… (F3)",
                &mut state.focus_search_requested,
                240.0,
                380.0,
            );
            ui.separator();
            if ui
                .checkbox(&mut config.auto_play_on_nav, "Auto-play W/S")
                .on_hover_text("Automatically play tracks as you move up/down with W/S or Arrows")
                .changed()
            {
                outcome.config_changed = true;
            }
            if ui
                .checkbox(&mut config.continuous_autoplay, "Auto-play Next")
                .on_hover_text(
                    "Automatically play the next track from 0:00 when the current track finishes",
                )
                .changed()
            {
                outcome.config_changed = true;
            }
            let nd_pct = config.needle_drop_percent.clamp(5, 80);
            if ui
                .checkbox(&mut config.needle_drop_preview, format!("{nd_pct}% Drop"))
                .on_hover_text(format!(
                    "Start previews {nd_pct}% into tracks > 20s instead of from the intro"
                ))
                .changed()
            {
                outcome.config_changed = true;
            }
            if ui
                .button("? Shortcuts")
                .on_hover_text("Show DJ keyboard shortcuts")
                .clicked()
            {
                state.show_shortcuts_help = !state.show_shortcuts_help;
            }
        });
    });

    ui.add_space(6.0);

    let search_needle = state.search.trim().to_ascii_lowercase();
    let mut filtered_proposals: Vec<&ReGenreProposalRow> = proposals
        .iter()
        .filter(|p| {
            if search_needle.is_empty() {
                return true;
            }
            p.file_name.to_ascii_lowercase().contains(&search_needle)
                || p.artist
                    .as_deref()
                    .is_some_and(|a| a.to_ascii_lowercase().contains(&search_needle))
                || p.title
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(&search_needle))
                || p.current_genre.to_ascii_lowercase().contains(&search_needle)
                || p.proposed_genre.to_ascii_lowercase().contains(&search_needle)
                || p.runner_ups
                    .iter()
                    .any(|r| r.genre.to_ascii_lowercase().contains(&search_needle))
        })
        .collect();

    if let Some(sc) = state.sort_col {
        let asc = state.sort_asc;
        filtered_proposals.sort_by(|a, b| compare_regene_proposals(a, b, sc, asc));
    }

    let visible_track_ids: Vec<i64> = filtered_proposals.iter().map(|p| p.track_id).collect();
    state.selection.retain_visible(&visible_track_ids);
    if let Some(aid) = state.pending_autoplay_focus_id.take() {
        if let Some(idx) = visible_track_ids.iter().position(|&id| id == aid) {
            state
                .selection
                .handle_row_click(&visible_track_ids, aid, false, false);
            state.pending_scroll_row = Some(idx);
        }
    }
    let prev_playing_id = audio.current_track_id();
    let mut acted_proposal_ids: Vec<i64> = Vec::new();

    // DJ Keyboard Controls (matching Library shortcuts when no text box or modal holds focus)
    let modal_open = !state.override_target_proposal_ids.is_empty()
        || state.tag_editor.is_some()
        || state.context_menu.is_some();
    if !ui.ctx().wants_keyboard_input() && !modal_open {
        let (shift, ctrl) =
            ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));

        // 1. Focus navigation: Up / W (-1), Down / S (+1), PageUp / PageDown, Home / End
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

        if let Some((idx, track_id)) = nav_step {
            state.pending_scroll_row = Some(idx);
            if config.auto_play_on_nav && !shift {
                if let Some(p) = filtered_proposals.get(idx) {
                    audio.play_track(
                        track_id,
                        Path::new(&p.file_path),
                        p.duration_secs,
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
                .or_else(|| visible_track_ids.first().copied());
            if let Some(tid) = target_id {
                if audio.current_track_id() == Some(tid) {
                    audio.toggle_pause();
                } else if let Some((idx, p)) = filtered_proposals
                    .iter()
                    .enumerate()
                    .find(|(_, pr)| pr.track_id == tid)
                {
                    if state.selection.focused_id().is_none() {
                        state
                            .selection
                            .handle_row_click(&visible_track_ids, tid, false, false);
                    }
                    state.pending_scroll_row = Some(idx);
                    audio.play_track(
                        tid,
                        Path::new(&p.file_path),
                        p.duration_secs,
                        config.needle_drop_preview,
                    );
                }
            }
        }

        // 3. Enter: Play next track (Shift+Enter: previous track)
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let delta = if shift { -1 } else { 1 };
            if let Some((idx, tid)) = state.selection.step_focus(&visible_track_ids, delta, false) {
                state.pending_scroll_row = Some(idx);
                if let Some(p) = filtered_proposals.get(idx) {
                    audio.play_track(
                        tid,
                        Path::new(&p.file_path),
                        p.duration_secs,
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

        // 5. Curation & Search: X checkbox, G Override Genre, E Edit Tags, Delete recycle, P Set, Ctrl+F/Slash, Ctrl+A, Esc
        if ui.input(|i| i.key_pressed(egui::Key::X)) {
            state.selection.toggle_highlighted_checked();
        }
        if ctrl && ui.input(|i| i.key_pressed(egui::Key::A)) {
            state.selection.select_all_checked(&visible_track_ids);
        }
        if (ctrl && ui.input(|i| i.key_pressed(egui::Key::F)))
            || (!shift && ui.input(|i| i.key_pressed(egui::Key::Slash)))
        {
            state.focus_search_requested = true;
        }
        if shift && ui.input(|i| i.key_pressed(egui::Key::Slash)) {
            state.show_shortcuts_help = !state.show_shortcuts_help;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Y)) {
            let matching_props = resolve_decision_target_proposals(
                &filtered_proposals,
                &visible_track_ids,
                &state.selection,
                audio.current_track_id(),
            );
            for p in matching_props {
                if !matches!(
                    p.decision,
                    ReGenreDecision::Approved | ReGenreDecision::Overridden(_)
                ) {
                    engine.send(EngineCommand::SetReGenreDecision {
                        proposal_id: p.id,
                        decision: ReGenreDecision::Approved,
                    });
                    acted_proposal_ids.push(p.id);
                }
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::K)) {
            let matching_props = resolve_decision_target_proposals(
                &filtered_proposals,
                &visible_track_ids,
                &state.selection,
                audio.current_track_id(),
            );
            for p in matching_props {
                if p.decision != ReGenreDecision::KeptOriginal {
                    engine.send(EngineCommand::SetReGenreDecision {
                        proposal_id: p.id,
                        decision: ReGenreDecision::KeptOriginal,
                    });
                    acted_proposal_ids.push(p.id);
                }
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::O) || i.key_pressed(egui::Key::G)) {
            let matching_props = resolve_decision_target_proposals(
                &filtered_proposals,
                &visible_track_ids,
                &state.selection,
                audio.current_track_id(),
            );
            if let Some(first) = matching_props.first() {
                state.override_genre_input = match &first.decision {
                    ReGenreDecision::Overridden(c) => c.clone(),
                    _ => first.proposed_genre.clone(),
                };
                state.override_target_proposal_ids =
                    matching_props.iter().map(|p| p.id).collect();
                state.override_just_opened = true;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::E)) {
            let targets = selected_or_focused_track_ids(&visible_track_ids, &state.selection);
            if !targets.is_empty() {
                outcome.edit_tags_track_ids = targets;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
            let targets = selected_or_focused_track_ids(&visible_track_ids, &state.selection);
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
        if ui.input(|i| i.key_pressed(egui::Key::P)) {
            let mut targets = selected_or_focused_track_ids(&visible_track_ids, &state.selection);
            if targets.is_empty() {
                if let Some(playing_id) = audio.current_track_id() {
                    targets.push(playing_id);
                }
            }
            if !targets.is_empty() {
                outcome.add_to_playlist_ids = targets;
            }
        }
    }

    // 3. Proposal Review Table
    if filtered_proposals.is_empty() {
        full_width_card(ui, |ui| {
            let msg = if !proposals.is_empty() && !search_needle.is_empty() {
                "No Re-genre proposals match your search.".to_string()
            } else {
                match state.filter {
                    ReGenreFilter::Pending => {
                        if model_installed {
                            "No pending genre mismatch proposals. Click 'Analyze Tracks' to scan your library."
                        } else {
                            "Download the Discogs-EffNet400 model above to analyze your tracks."
                        }
                    }
                    ReGenreFilter::Approved => {
                        "No approved proposals queued. Approve or override pending proposals, then click 'Apply Approved Changes'."
                    }
                    ReGenreFilter::Kept => "No proposals marked as Kept Original.",
                    ReGenreFilter::Applied => "No Re-genre changes have been applied yet.",
                    ReGenreFilter::Matched => "No tracks confirmed matching yet.",
                }
                .to_string()
            };
            ui.label(RichText::new(msg).color(text_muted()));
        });
    } else {
        let checked_count = visible_track_ids
            .iter()
            .filter(|id| state.selection.is_checked(**id))
            .count();
        let all_selected = !visible_track_ids.is_empty() && checked_count == visible_track_ids.len();
        let (shift_down, ctrl_down) =
            ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
        let mut pending_ctx_open: Option<(usize, Pos2)> = None;

        full_width_card(ui, |ui| {
            let table_avail_w = ui.available_width();
            let col_specs = [
                TableColumnSpec {
                    fixed: true,
                    default_w: 28.0,
                    min_w: 28.0,
                    flex: 0.0,
                },
                TableColumnSpec {
                    fixed: false,
                    default_w: 340.0,
                    min_w: 210.0,
                    flex: 4.0,
                },
                TableColumnSpec {
                    fixed: false,
                    default_w: 115.0,
                    min_w: 76.0,
                    flex: 1.0,
                },
                TableColumnSpec {
                    fixed: false,
                    default_w: 205.0,
                    min_w: 135.0,
                    flex: 2.0,
                },
                TableColumnSpec {
                    fixed: false,
                    default_w: 108.0,
                    min_w: 84.0,
                    flex: 0.5,
                },
                TableColumnSpec {
                    fixed: false,
                    default_w: 190.0,
                    min_w: 160.0,
                    flex: 0.5,
                },
            ];
            let (fitted, reset_cols) = adaptive_table_prepare(
                ui,
                "regene_adaptive_cols",
                6,
                &col_specs,
                table_avail_w,
            );
            let mut actual_widths: Vec<f32> = Vec::new();

            ScrollArea::horizontal()
                .id_salt("regene_table_hscroll")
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
                    let row_h = list_two_line_row_height(30.0);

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
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    state,
                                    ReGenreSortColumn::Track,
                                    "Track (click to play / stop)",
                                );
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    state,
                                    ReGenreSortColumn::CurrentGenre,
                                    "Current Genre",
                                );
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    state,
                                    ReGenreSortColumn::ProposedGenre,
                                    "Proposed Genre & Runner-ups",
                                );
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    state,
                                    ReGenreSortColumn::Confidence,
                                    "Confidence",
                                );
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    state,
                                    ReGenreSortColumn::Decision,
                                    "Decision",
                                );
                            });
                        })
                        .body(|body| {
                            actual_widths = body.widths().to_vec();
                            body.rows(row_h, filtered_proposals.len(), |mut row| {
                                let row_idx = row.index();
                                let p = filtered_proposals[row_idx];
                                let is_playing_row = audio.current_track_id() == Some(p.track_id);
                                row.set_selected(state.selection.is_highlighted(p.track_id));

                                row.col(|ui| {
                                    let mut checked = state.selection.is_checked(p.track_id);
                                    let resp = ui.checkbox(&mut checked, "");
                                    if resp.changed() {
                                        state.selection.handle_checkbox_toggle(
                                            &visible_track_ids,
                                            p.track_id,
                                            checked,
                                            shift_down,
                                        );
                                    }
                                });

                                row.col(|ui| {
                                    let label = regene_track_display_label(p);

                                    ui.horizontal(|ui| {
                                        let track_text = if is_playing_row {
                                            RichText::new(format!("🔊 {label}"))
                                                .size(row_font)
                                                .strong()
                                                .color(accent_emerald())
                                        } else {
                                            RichText::new(&label)
                                                .size(row_font)
                                                .color(text_primary())
                                        };

                                        let resp = ui
                                            .add(
                                                egui::Label::new(track_text)
                                                    .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(if is_playing_row {
                                                format!("Click to stop • {}", p.file_path)
                                            } else {
                                                format!("Click to play • {}", p.file_path)
                                            });

                                        if resp.clicked() {
                                            state.selection.handle_row_click(
                                                &visible_track_ids,
                                                p.track_id,
                                                shift_down,
                                                ctrl_down,
                                            );
                                            if !shift_down && !ctrl_down {
                                                if is_playing_row {
                                                    audio.stop();
                                                } else {
                                                    audio.play_track(
                                                        p.track_id,
                                                        Path::new(&p.file_path),
                                                        p.duration_secs,
                                                        config.needle_drop_preview,
                                                    );
                                                }
                                            }
                                        }
                                        if resp.secondary_clicked() {
                                            let pos = resp
                                                .interact_pointer_pos()
                                                .unwrap_or(resp.rect.left_bottom());
                                            pending_ctx_open = Some((row_idx, pos));
                                        }

                                        if is_playing_row {
                                            render_inline_scrubber(
                                                ui,
                                                ("regene_scrub", p.id),
                                                160.0,
                                                audio,
                                            );
                                        }
                                    });
                                });

                                row.col(|ui| {
                                    let color = if p.current_genre == "UNKNOWN" {
                                        accent_amber()
                                    } else {
                                        text_muted()
                                    };
                                    ui.label(
                                        RichText::new(&p.current_genre)
                                            .size(row_font)
                                            .color(color),
                                    );
                                });

                                row.col(|ui| {
                                    let target_label = match &p.decision {
                                        ReGenreDecision::Overridden(custom) => {
                                            format!("{custom} (custom)")
                                        }
                                        _ => p.proposed_genre.clone(),
                                    };
                                    let runner_text = if p.runner_ups.is_empty() {
                                        String::new()
                                    } else {
                                        let subs: Vec<String> = p
                                            .runner_ups
                                            .iter()
                                            .take(2)
                                            .map(|r| {
                                                format!("{} {:.0}%", r.genre, r.confidence * 100.0)
                                            })
                                            .collect();
                                        format!("Also: {}", subs.join(", "))
                                    };
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(target_label)
                                                .size(row_font)
                                                .strong()
                                                .color(accent_purple()),
                                        );
                                        if !runner_text.is_empty() {
                                            ui.label(
                                                RichText::new(runner_text)
                                                    .size(sub_font)
                                                    .color(text_muted()),
                                            );
                                        }
                                    });
                                });

                                row.col(|ui| {
                                    let conf_color = if p.confidence >= 0.65 {
                                        accent_emerald()
                                    } else if p.confidence >= 0.40 {
                                        accent_cyan()
                                    } else {
                                        accent_amber()
                                    };
                                    ui.add(
                                        ProgressBar::new(p.confidence.clamp(0.0, 1.0))
                                            .fill(conf_color)
                                            .text(format!("{:.0}%", p.confidence * 100.0))
                                            .desired_width(90.0)
                                            .desired_height(15.0),
                                    );
                                });

                                row.col(|ui| {
                                    match &p.decision {
                                        ReGenreDecision::Applied => {
                                            status_pill(ui, "Applied", accent_emerald());
                                        }
                                        ReGenreDecision::Matched => {
                                            status_pill(ui, "Matched", accent_cyan());
                                        }
                                        _ => {
                                            let is_approved = matches!(
                                                p.decision,
                                                ReGenreDecision::Approved
                                                    | ReGenreDecision::Overridden(_)
                                            );
                                            if !is_approved
                                                && ui
                                                    .small_button(
                                                        RichText::new("Approve")
                                                            .color(accent_emerald()),
                                                    )
                                                    .on_hover_text("Approve proposed genre (Y)")
                                                    .clicked()
                                            {
                                                engine.send(EngineCommand::SetReGenreDecision {
                                                    proposal_id: p.id,
                                                    decision: ReGenreDecision::Approved,
                                                });
                                                acted_proposal_ids.push(p.id);
                                            }
                                            if ui
                                                .small_button(
                                                    RichText::new("Override…").color(accent_cyan()),
                                                )
                                                .on_hover_text("Override with custom genre (O / G)")
                                                .clicked()
                                            {
                                                state.override_target_proposal_ids = vec![p.id];
                                                state.override_just_opened = true;
                                                state.override_genre_input = match &p.decision {
                                                    ReGenreDecision::Overridden(c) => c.clone(),
                                                    _ => p.proposed_genre.clone(),
                                                };
                                            }
                                            if p.decision != ReGenreDecision::KeptOriginal
                                                && ui
                                                    .small_button("Keep")
                                                    .on_hover_text("Keep original genre (K)")
                                                    .clicked()
                                            {
                                                engine.send(EngineCommand::SetReGenreDecision {
                                                    proposal_id: p.id,
                                                    decision: ReGenreDecision::KeptOriginal,
                                                });
                                                acted_proposal_ids.push(p.id);
                                            }
                                        }
                                    }
                                });

                                if row.response().clicked() {
                                    state.selection.handle_row_click(
                                        &visible_track_ids,
                                        p.track_id,
                                        shift_down,
                                        ctrl_down,
                                    );
                                }
                                if row.response().secondary_clicked() && pending_ctx_open.is_none()
                                {
                                    let pos = row
                                        .response()
                                        .interact_pointer_pos()
                                        .unwrap_or(row.response().rect.left_bottom());
                                    pending_ctx_open = Some((row_idx, pos));
                                }
                            });
                        });
                });
            adaptive_table_record_widths(
                ui,
                "regene_adaptive_cols",
                6,
                &col_specs,
                &actual_widths,
                reset_cols,
            );
        });

        if let Some((row_idx, pos)) = pending_ctx_open {
            if let Some(primary) = filtered_proposals.get(row_idx) {
                let target_track_ids: Vec<i64> =
                    if state.selection.is_checked(primary.track_id)
                        && state.selection.checked_ids.len() > 1
                    {
                        visible_track_ids
                            .iter()
                            .copied()
                            .filter(|id| state.selection.is_checked(*id))
                            .collect()
                    } else if state.selection.is_highlighted(primary.track_id)
                        && state.selection.highlighted_ids.len() > 1
                    {
                        visible_track_ids
                            .iter()
                            .copied()
                            .filter(|id| state.selection.is_highlighted(*id))
                            .collect()
                    } else {
                        state.selection.handle_row_click(
                            &visible_track_ids,
                            primary.track_id,
                            false,
                            false,
                        );
                        vec![primary.track_id]
                    };

                let target_proposal_ids: Vec<i64> = filtered_proposals
                    .iter()
                    .filter(|pr| {
                        target_track_ids.contains(&pr.track_id)
                            && !matches!(
                                pr.decision,
                                ReGenreDecision::Applied | ReGenreDecision::Matched
                            )
                    })
                    .map(|pr| pr.id)
                    .collect();

                let primary_label = regene_track_display_label(primary);
                let primary_proposed_genre = match &primary.decision {
                    ReGenreDecision::Overridden(c) => c.clone(),
                    _ => primary.proposed_genre.clone(),
                };
                let primary_runner_ups = primary
                    .runner_ups
                    .iter()
                    .take(2)
                    .map(|r| (r.genre.clone(), r.confidence))
                    .collect();

                state.context_menu = Some(ReGenreContextMenu {
                    pos,
                    target_track_ids,
                    target_proposal_ids,
                    primary_track_id: primary.track_id,
                    primary_label,
                    primary_path: primary.file_path.clone(),
                    primary_duration: primary.duration_secs,
                    primary_proposed_genre,
                    primary_runner_ups,
                    playlist_picker_open: false,
                    playlist_search: String::new(),
                    playlist_search_just_opened: false,
                    just_opened: true,
                });
            }
        }
    }

    // Override Genre Modal with live type-to-autocomplete dropdown (single or bulk via G)
    if !state.override_target_proposal_ids.is_empty() {
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            state.override_target_proposal_ids.clear();
        } else {
            let genre_engine = GenreEngine::new(&config.genre_aliases);
            let mut all_genres: BTreeSet<String> = genre_engine.known_genres().into_iter().collect();
            for g in library_genres {
                if !g.genre.is_empty() && g.genre != "UNKNOWN" && g.genre != "DUPES" {
                    all_genres.insert(g.genre.clone());
                }
            }

            let needle = state.override_genre_input.trim().to_lowercase();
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

            let prop_count = state.override_target_proposal_ids.len();
            egui::Window::new("Override Proposed Genre")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(280.0);
                    ui.label(if prop_count > 1 {
                        if in_place {
                            format!("Enter or pick genre tag for {prop_count} selected proposals:")
                        } else {
                            format!("Enter or pick genre folder for {prop_count} selected proposals:")
                        }
                    } else if in_place {
                        "Enter or pick the correct genre tag:".to_string()
                    } else {
                        "Enter or pick the correct genre folder:".to_string()
                    });

                    let input_resp = ui.add(
                        egui::TextEdit::singleline(&mut state.override_genre_input)
                            .hint_text("Type to search genres…")
                            .desired_width(280.0),
                    );
                    if state.override_just_opened {
                        input_resp.request_focus();
                        state.override_just_opened = false;
                    }

                    let submitted_enter = input_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !state.override_genre_input.trim().is_empty();

                    egui::Frame::none()
                        .fill(bg_elevated())
                        .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                        .rounding(egui::Rounding::same(6.0))
                        .inner_margin(egui::Margin::same(6.0))
                        .show(ui, |ui| {
                            ui.set_min_width(268.0);
                            if filtered.is_empty() {
                                let hint_msg = if in_place {
                                    format!(
                                        "Will write new genre tag '{}'",
                                        state.override_genre_input.trim()
                                    )
                                } else {
                                    format!(
                                        "Will create new genre folder '{}'",
                                        state.override_genre_input.trim()
                                    )
                                };
                                ui.label(
                                    RichText::new(hint_msg)
                                        .size(11.5)
                                        .color(accent_amber()),
                                );
                            } else {
                                ScrollArea::vertical()
                                    .id_salt("regene_override_autocomplete_scroll")
                                    .max_height(150.0)
                                    .show(ui, |ui| {
                                        for g in &filtered {
                                            let is_exact = state
                                                .override_genre_input
                                                .trim()
                                                .eq_ignore_ascii_case(g);
                                            if ui
                                                .selectable_label(
                                                    is_exact,
                                                    RichText::new(g).size(12.5),
                                                )
                                                .clicked()
                                            {
                                                state.override_genre_input = g.clone();
                                            }
                                        }
                                    });
                            }
                        });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let can_apply = !state.override_genre_input.trim().is_empty();
                        let clicked = ui
                            .add_enabled(can_apply, egui::Button::new("Save Override"))
                            .clicked();
                        if can_apply && (clicked || submitted_enter) {
                            let chosen = state.override_genre_input.trim().to_string();
                            for &proposal_id in &state.override_target_proposal_ids {
                                engine.send(EngineCommand::SetReGenreDecision {
                                    proposal_id,
                                    decision: ReGenreDecision::Overridden(chosen.clone()),
                                });
                                acted_proposal_ids.push(proposal_id);
                            }
                            state.override_target_proposal_ids.clear();
                        }
                        if ui.button("Cancel").clicked() {
                            state.override_target_proposal_ids.clear();
                        }
                    });
                });
        }
    }

    let ctx_acted = render_regene_context_menu(
        ui.ctx(),
        config,
        playlists,
        active_playlist_name,
        state,
        audio,
        engine,
        &mut outcome,
    );
    acted_proposal_ids.extend(ctx_acted);

    advance_play_after_regene_decision(
        &acted_proposal_ids,
        &filtered_proposals,
        &visible_track_ids,
        state,
        config,
        audio,
    );

    let now_playing = audio.current_track_id();
    if let Some(cid) = now_playing {
        if visible_track_ids.contains(&cid)
            && (now_playing != prev_playing_id
                || audio.queue_source() == Some(PlaybackSource::ReGenre))
        {
            let q = filtered_proposals
                .iter()
                .map(|p| {
                    PlaybackQueueItem::new(
                        p.track_id,
                        std::path::PathBuf::from(&p.file_path),
                        p.duration_secs,
                    )
                })
                .collect();
            audio.set_playback_queue(PlaybackSource::ReGenre, q);
        }
    }

    if render_shared_tag_editor_modal(
        ui.ctx(),
        config,
        library_genres,
        &mut state.tag_editor,
        audio,
        engine,
    ) {
        outcome.config_changed = true;
    }
    render_regene_shortcuts_window(ui.ctx(), state);

    outcome
}

#[allow(clippy::too_many_arguments)]
fn render_regene_context_menu(
    ctx: &egui::Context,
    config: &AppConfig,
    playlists: &[PlaylistSummary],
    active_playlist_name: &str,
    state: &mut ReGenreViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut ReGenreRenderOutcome,
) -> Vec<i64> {
    let mut acted_ids = Vec::new();
    let Some(mut menu) = state.context_menu.take() else {
        return acted_ids;
    };

    let mut close_menu = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close_menu = true;
    }

    let area_resp = egui::Area::new(egui::Id::new("regene_track_context_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(menu.pos)
        .constrain(true)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(bg_surface())
                .stroke(Stroke::new(1.5_f32, accent_cyan()))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::same(10.0))
                .shadow(egui::epaint::Shadow {
                    offset: egui::vec2(0.0, 6.0),
                    blur: 14.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(150),
                })
                .show(ui, |ui| {
                    ui.set_width(275.0);
                    let header_lbl = if menu.target_track_ids.len() == 1 {
                        menu.primary_label.clone()
                    } else {
                        format!("{} selected tracks", menu.target_track_ids.len())
                    };
                    ui.label(
                        RichText::new(header_lbl)
                            .strong()
                            .size(12.5)
                            .color(accent_cyan()),
                    );
                    ui.add_space(4.0);

                    // --- Section 1: Re-genre Decisions ---
                    if !menu.target_proposal_ids.is_empty() {
                        let approve_lbl = if menu.target_proposal_ids.len() > 1 {
                            format!("Approve Proposed ({})", menu.target_proposal_ids.len())
                        } else {
                            format!("Approve -> {}", menu.primary_proposed_genre)
                        };
                        if ui
                            .selectable_label(
                                false,
                                RichText::new(approve_lbl).strong().color(accent_emerald()),
                            )
                            .clicked()
                        {
                            for &pid in &menu.target_proposal_ids {
                                engine.send(EngineCommand::SetReGenreDecision {
                                    proposal_id: pid,
                                    decision: ReGenreDecision::Approved,
                                });
                                acted_ids.push(pid);
                            }
                            close_menu = true;
                        }

                        if ui
                            .selectable_label(
                                false,
                                RichText::new("Override Genre... (O / G)").color(accent_cyan()),
                            )
                            .clicked()
                        {
                            state.override_genre_input = menu.primary_proposed_genre.clone();
                            state.override_target_proposal_ids = menu.target_proposal_ids.clone();
                            state.override_just_opened = true;
                            close_menu = true;
                        }

                        if menu.target_proposal_ids.len() == 1 {
                            for (rg, conf) in &menu.primary_runner_ups {
                                let lbl = format!("Use \"{rg}\" ({:.0}%)", conf * 100.0);
                                if ui
                                    .selectable_label(
                                        false,
                                        RichText::new(lbl).color(accent_purple()),
                                    )
                                    .clicked()
                                {
                                    engine.send(EngineCommand::SetReGenreDecision {
                                        proposal_id: menu.target_proposal_ids[0],
                                        decision: ReGenreDecision::Overridden(rg.clone()),
                                    });
                                    acted_ids.push(menu.target_proposal_ids[0]);
                                    close_menu = true;
                                }
                            }
                        }

                        if ui.selectable_label(false, "Keep Original Genre (K)").clicked() {
                            for &pid in &menu.target_proposal_ids {
                                engine.send(EngineCommand::SetReGenreDecision {
                                    proposal_id: pid,
                                    decision: ReGenreDecision::KeptOriginal,
                                });
                                acted_ids.push(pid);
                            }
                            close_menu = true;
                        }

                        ui.separator();
                    }

                    // --- Section 2: Playlists ---
                    if ui
                        .selectable_label(
                            false,
                            RichText::new(format!(
                                "Add to Current Set ({active_playlist_name}) (P)"
                            ))
                            .strong()
                            .color(accent_emerald()),
                        )
                        .clicked()
                    {
                        outcome.add_to_playlist_ids = menu.target_track_ids.clone();
                        close_menu = true;
                    }

                    let picker_arrow = if menu.playlist_picker_open { "v" } else { ">" };
                    if ui
                        .selectable_label(
                            menu.playlist_picker_open,
                            RichText::new(format!("{picker_arrow} Add to Any Playlist..."))
                                .color(accent_cyan()),
                        )
                        .clicked()
                    {
                        menu.playlist_picker_open = !menu.playlist_picker_open;
                        if menu.playlist_picker_open {
                            menu.playlist_search_just_opened = true;
                        }
                    }

                    if menu.playlist_picker_open {
                        egui::Frame::none()
                            .fill(bg_elevated())
                            .stroke(Stroke::new(1.0_f32, border_subtle()))
                            .rounding(Rounding::same(6.0))
                            .inner_margin(Margin::same(6.0))
                            .show(ui, |ui| {
                                ui.set_min_width(250.0);
                                let pl_search_resp = ui.add(
                                    egui::TextEdit::singleline(&mut menu.playlist_search)
                                        .hint_text("Search or create playlist...")
                                        .desired_width(238.0),
                                );
                                if menu.playlist_search_just_opened {
                                    pl_search_resp.request_focus();
                                    menu.playlist_search_just_opened = false;
                                }
                                let pq = menu.playlist_search.trim().to_ascii_lowercase();
                                let matched_pl: Vec<&PlaylistSummary> = playlists
                                    .iter()
                                    .filter(|pl| {
                                        pq.is_empty() || pl.name.to_ascii_lowercase().contains(&pq)
                                    })
                                    .collect();
                                let exact_match = !pq.is_empty()
                                    && playlists
                                        .iter()
                                        .any(|pl| pl.name.trim().eq_ignore_ascii_case(&pq));

                                ui.add_space(3.0);
                                if !matched_pl.is_empty() {
                                    ScrollArea::vertical()
                                        .id_salt("regene_ctx_playlist_scroll")
                                        .max_height(130.0)
                                        .show(ui, |ui| {
                                            for pl in matched_pl {
                                                let lbl =
                                                    format!("{} ({})", pl.name, pl.track_count);
                                                if ui.selectable_label(false, lbl).clicked() {
                                                    outcome.add_to_existing_playlist = Some((
                                                        pl.id,
                                                        pl.name.clone(),
                                                        menu.target_track_ids.clone(),
                                                    ));
                                                    close_menu = true;
                                                }
                                            }
                                        });
                                } else {
                                    ui.label(
                                        RichText::new("No matching saved playlists")
                                            .size(11.0)
                                            .color(text_muted()),
                                    );
                                }

                                let raw_new_name = menu.playlist_search.trim();
                                if !raw_new_name.is_empty() && !exact_match {
                                    ui.add_space(3.0);
                                    if ui
                                        .button(
                                            RichText::new(format!(
                                                "+ Create \"{raw_new_name}\" & Add"
                                            ))
                                            .size(11.5)
                                            .strong()
                                            .color(accent_emerald()),
                                        )
                                        .clicked()
                                    {
                                        outcome.create_playlist_with_tracks = Some((
                                            raw_new_name.to_string(),
                                            menu.target_track_ids.clone(),
                                        ));
                                        close_menu = true;
                                    }
                                }
                            });
                    }

                    ui.separator();

                    // --- Section 3: DJ Utilities ---
                    if ui
                        .selectable_label(
                            false,
                            RichText::new("Edit All Tags... (E)").color(accent_cyan()),
                        )
                        .clicked()
                    {
                        outcome.edit_tags_track_ids = menu.target_track_ids.clone();
                        close_menu = true;
                    }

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
                            audio.play_track(
                                menu.primary_track_id,
                                Path::new(&menu.primary_path),
                                menu.primary_duration,
                                config.needle_drop_preview,
                            );
                        }
                        close_menu = true;
                    }

                    let ai_lbl = if menu.target_track_ids.len() > 1 {
                        format!("Analyze for AI ({} tracks)", menu.target_track_ids.len())
                    } else {
                        "Analyze for AI".to_string()
                    };
                    if ui
                        .selectable_label(false, RichText::new(ai_lbl).color(accent_pink()))
                        .clicked()
                    {
                        outcome.analyze_ai_track_ids = menu.target_track_ids.clone();
                        close_menu = true;
                    }

                    if let Some(parent) = Path::new(&menu.primary_path).parent() {
                        if ui.selectable_label(false, "Show in Explorer").clicked() {
                            open_in_explorer(parent);
                            close_menu = true;
                        }
                    }

                    if ui.selectable_label(false, "Copy File Path").clicked() {
                        ctx.copy_text(menu.primary_path.clone());
                        close_menu = true;
                    }

                    ui.separator();

                    // --- Section 4: Recycle Bin ---
                    if ui
                        .selectable_label(
                            false,
                            RichText::new("Move to Recycle Bin (Delete)").color(accent_amber()),
                        )
                        .clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if menu.target_track_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::DeleteTracks {
                            ids: menu.target_track_ids.clone(),
                            permanent: false,
                        });
                        for id in &menu.target_track_ids {
                            state.selection.checked_ids.remove(id);
                        }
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
    acted_ids
}

fn render_regene_shortcuts_window(ctx: &egui::Context, state: &mut ReGenreViewState) {
    if !state.show_shortcuts_help {
        return;
    }
    let mut keep_open = true;
    egui::Window::new("Re-genre Lab Keyboard Shortcuts")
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
                ("P", "Add checked / highlighted / playing track(s) to current Set"),
                ("Y", "Approve proposed genre on playing track (or selected if none playing)"),
                ("O / G", "Override / assign Genre on playing track (or selected if none playing)"),
                ("K", "Keep original genre on playing track (or selected if none playing)"),
                ("E", "Edit embedded tags in place (Genre, Artist, Title, Album, BPM, Key, Comment)"),
                ("Delete", "Move selected / focused tracks to Recycle Bin"),
                ("F3 / Ctrl+F or /", "Focus search box & replace existing text"),
                ("Ctrl+A / Esc", "Tick all visible / Clear row highlight"),
                ("Right-Click row", "Approve/Override/Runner-up, Playlists, Tags, AI Scan, Recycle"),
            ];
            egui::Grid::new("regene_shortcuts_grid")
                .num_columns(2)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    for (k, desc) in rows {
                        ui.label(RichText::new(k).monospace().strong().color(accent_cyan()));
                        ui.label(RichText::new(desc).color(text_primary()));
                        ui.end_row();
                    }
                });
        });
    state.show_shortcuts_help = keep_open;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_row(
        id: i64,
        artist: &str,
        title: &str,
        current: &str,
        proposed: &str,
        confidence: f32,
        decision: ReGenreDecision,
    ) -> ReGenreProposalRow {
        ReGenreProposalRow {
            id,
            track_id: id,
            file_path: format!("C:\\music\\track_{id}.mp3"),
            file_name: format!("track_{id}.mp3"),
            artist: Some(artist.to_string()),
            title: Some(title.to_string()),
            duration_secs: Some(240.0),
            file_size: 10_000,
            current_genre: current.to_string(),
            proposed_genre: proposed.to_string(),
            confidence,
            runner_ups: Vec::new(),
            analyzer_model: "EffNet".to_string(),
            decision,
            created_at: "2026-12-07T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn regene_column_sorting_orders_all_columns_asc_and_desc() {
        let a = stub_row(
            1,
            "Zeta",
            "Alpha",
            "Techno",
            "House",
            0.55,
            ReGenreDecision::Approved,
        );
        let b = stub_row(
            2,
            "Alpha",
            "Beta",
            "Ambient",
            "Trance",
            0.85,
            ReGenreDecision::Pending,
        );
        let c = stub_row(
            3,
            "Mid",
            "Gamma",
            "House",
            "Breakbeat",
            0.70,
            ReGenreDecision::KeptOriginal,
        );
        let mut list = [&a, &b, &c];

        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::Track, true));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 3, 1]);
        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::Track, false));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 3, 2]);

        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::CurrentGenre, true));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 3, 1]);
        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::CurrentGenre, false));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 3, 2]);

        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::ProposedGenre, true));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![3, 1, 2]);
        list.sort_by(|x, y| {
            compare_regene_proposals(x, y, ReGenreSortColumn::ProposedGenre, false)
        });
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 1, 3]);

        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::Confidence, true));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 3, 2]);
        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::Confidence, false));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 3, 1]);

        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::Decision, true));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 1, 3]);
        list.sort_by(|x, y| compare_regene_proposals(x, y, ReGenreSortColumn::Decision, false));
        assert_eq!(list.iter().map(|r| r.id).collect::<Vec<_>>(), vec![3, 1, 2]);
    }

    #[test]
    fn regene_decision_targets_prioritize_playing_then_selection() {
        let mut a = stub_row(1, "A", "One", "House", "Tech House", 0.9, ReGenreDecision::Pending);
        a.track_id = 101;
        let mut b = stub_row(2, "B", "Two", "House", "Minimal", 0.8, ReGenreDecision::Pending);
        b.track_id = 102;
        let mut c = stub_row(3, "C", "Three", "Techno", "House", 0.7, ReGenreDecision::Applied);
        c.track_id = 103;
        let filtered = vec![&a, &b, &c];
        let visible_ids = vec![101, 102, 103];

        let mut sel = MultiSelectState::default();
        sel.checked_ids.insert(101);
        sel.handle_row_click(&visible_ids, 101, false, false);

        // Playing track wins over checked/highlighted row
        let playing_target =
            resolve_decision_target_proposals(&filtered, &visible_ids, &sel, Some(102));
        assert_eq!(playing_target.iter().map(|p| p.id).collect::<Vec<_>>(), vec![2]);

        // Nothing playing -> falls back to selected tracks
        let sel_targets = resolve_decision_target_proposals(&filtered, &visible_ids, &sel, None);
        assert_eq!(sel_targets.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1]);

        // Playing track already Applied -> falls back cleanly to selection instead of acting on Applied
        let applied_playing =
            resolve_decision_target_proposals(&filtered, &visible_ids, &sel, Some(103));
        assert_eq!(
            applied_playing.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![1]
        );
    }
}
