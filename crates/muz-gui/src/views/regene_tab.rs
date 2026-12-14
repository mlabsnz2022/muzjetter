use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::Path;

use egui::{Margin, Pos2, ProgressBar, RichText, Rounding, ScrollArea, Stroke, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    AppConfig, EngineCommand, EngineHandle, GenreCount, GenreEngine, PlaylistSummary,
    ReGenreCounts, ReGenreDecision, ReGenreProposalRow, ReGenreScope, TaskProgress,
    EXTRA_METADATA_COLUMNS,
};

use crate::audio::{
    next_track_index_after_delete, render_inline_scrubber, shift_digit_seek_fraction, AudioPlayer,
    PlaybackQueueItem, PlaybackSource,
};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_purple, accent_red,
    adaptive_table_prepare, adaptive_table_record_widths, bg_elevated, border_subtle,
    compact_vector_toggle_button, context_menu_frame, full_width_card, list_header_height,
    list_text_secondary_size, list_text_size, list_two_line_row_height, palette,
    prominent_search_bar, responsive_split_bar, status_pill, status_pill_colors,
    styled_tab_button, text_muted, text_primary, toolbar_wrapped, TableColumnSpec, UiIcon,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::genre_ui::genre_color;
use crate::views::library::{render_shared_tag_editor_modal, TagEditorState};
use crate::views::playlist::start_track_drag;
use crate::views::selection::MultiSelectState;
use crate::views::table_meta::{
    compare_meta_column, render_meta_cell, TrackMetaColumn, TrackMetaView,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReGenreSortColumn {
    Track,
    CurrentGenre,
    ProposedGenre,
    Confidence,
    Decision,
    Meta(TrackMetaColumn),
}

impl ReGenreSortColumn {
    pub fn label(self) -> &'static str {
        match self {
            Self::Track => "Track",
            Self::CurrentGenre => "Current Genre",
            Self::ProposedGenre => "Proposed Genre",
            Self::Confidence => "Confidence",
            Self::Decision => "Decision",
            Self::Meta(m) => m.label(),
        }
    }

    pub fn default_asc(self) -> bool {
        match self {
            Self::Track | Self::CurrentGenre | Self::ProposedGenre | Self::Decision => true,
            Self::Confidence => false,
            Self::Meta(m) => m.default_asc(),
        }
    }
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
    pub all_tracks_genre_filter: Option<String>,
    pub sort_col: Option<ReGenreSortColumn>,
    pub sort_asc: bool,
    pub search: String,
    pub focus_search_requested: bool,
    pub selection: MultiSelectState,
    pub last_visible_ids: Vec<i64>,
    pub pending_scroll_row: Option<usize>,
    pub pending_autoplay_focus_id: Option<i64>,
    pub show_shortcuts_help: bool,
    pub override_target_proposal_ids: Vec<i64>,
    pub override_target_track_ids: Vec<i64>,
    pub override_genre_input: String,
    pub override_just_opened: bool,
    pub context_menu: Option<ReGenreContextMenu>,
    pub tag_editor: Option<TagEditorState>,
    pub quick_pills_edit_mode: bool,
    pub add_quick_pill_open: bool,
    pub add_quick_pill_input: String,
    pub add_quick_pill_just_opened: bool,
    #[allow(clippy::type_complexity)]
    pub last_queue_signature:
        Option<(usize, Option<i64>, Option<i64>, Option<ReGenreSortColumn>, bool, bool)>,
}

impl Default for ReGenreViewState {
    fn default() -> Self {
        Self {
            scope: ReGenreScope::AllLibrary,
            min_confidence: 0.30,
            force_reanalyze: false,
            filter: ReGenreFilter::Pending,
            all_tracks_genre_filter: None,
            sort_col: None,
            sort_asc: true,
            search: String::new(),
            focus_search_requested: false,
            selection: MultiSelectState::default(),
            last_visible_ids: Vec::new(),
            pending_scroll_row: None,
            pending_autoplay_focus_id: None,
            show_shortcuts_help: false,
            override_target_proposal_ids: Vec::new(),
            override_target_track_ids: Vec::new(),
            override_genre_input: String::new(),
            override_just_opened: false,
            context_menu: None,
            tag_editor: None,
            quick_pills_edit_mode: false,
            add_quick_pill_open: false,
            add_quick_pill_input: String::new(),
            add_quick_pill_just_opened: false,
            last_queue_signature: None,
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

fn cmp_ci(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

pub fn compare_regene_proposals(
    a: &ReGenreProposalRow,
    b: &ReGenreProposalRow,
    col: ReGenreSortColumn,
    asc: bool,
) -> Ordering {
    let ord = match col {
        ReGenreSortColumn::Track => {
            let o = cmp_ci(
                &regene_track_display_label(a),
                &regene_track_display_label(b),
            );
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        ReGenreSortColumn::CurrentGenre => {
            let o = cmp_ci(&a.current_genre, &b.current_genre);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        ReGenreSortColumn::ProposedGenre => match (a.has_proposal, b.has_proposal) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {
                return cmp_ci(
                    &regene_track_display_label(a),
                    &regene_track_display_label(b),
                )
                .then_with(|| b.track_id.cmp(&a.track_id));
            }
            (true, true) => {
                let o = cmp_ci(regene_proposed_sort_key(a), regene_proposed_sort_key(b));
                if asc {
                    o
                } else {
                    o.reverse()
                }
            }
        },
        ReGenreSortColumn::Confidence => match (a.has_proposal, b.has_proposal) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {
                return cmp_ci(
                    &regene_track_display_label(a),
                    &regene_track_display_label(b),
                )
                .then_with(|| b.track_id.cmp(&a.track_id));
            }
            (true, true) => compare_f32_nan_last(a.confidence, b.confidence, asc),
        },
        ReGenreSortColumn::Decision => match (a.has_proposal, b.has_proposal) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {
                return cmp_ci(
                    &regene_track_display_label(a),
                    &regene_track_display_label(b),
                )
                .then_with(|| b.track_id.cmp(&a.track_id));
            }
            (true, true) => {
                let (ra, ca) = regene_decision_rank(&a.decision);
                let (rb, cb) = regene_decision_rank(&b.decision);
                let o = ra.cmp(&rb).then_with(|| cmp_ci(ca, cb));
                if asc {
                    o
                } else {
                    o.reverse()
                }
            }
        },
        ReGenreSortColumn::Meta(mcol) => compare_meta_column(
            &TrackMetaView::from_regene(a),
            &TrackMetaView::from_regene(b),
            mcol,
            asc,
        ),
    };
    ord.then_with(|| b.confidence.total_cmp(&a.confidence))
        .then_with(|| b.id.cmp(&a.id))
        .then_with(|| b.track_id.cmp(&a.track_id))
}

fn render_regene_sort_header(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut ReGenreViewState,
    outcome: &mut ReGenreRenderOutcome,
    col: ReGenreSortColumn,
    clicked_meta: Option<TrackMetaColumn>,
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

    let hover_tip = "Click to sort ascending/descending • Right-click for Sort & Columns";
    let lbl_resp = ui
        .add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover_tip);

    let mut toggle_sort = lbl_resp.clicked();
    lbl_resp.context_menu(|ui| {
        render_regene_header_menu(ui, config, state, outcome, Some(col), clicked_meta);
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
            render_regene_header_menu(ui, config, state, outcome, Some(col), clicked_meta);
        });
    }

    if toggle_sort {
        if state.sort_col == Some(col) {
            state.sort_asc = !state.sort_asc;
        } else {
            state.sort_col = Some(col);
            state.sort_asc = col.default_asc();
        }
    }
}

fn render_regene_header_menu(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut ReGenreViewState,
    outcome: &mut ReGenreRenderOutcome,
    clicked_sort: Option<ReGenreSortColumn>,
    clicked_meta: Option<TrackMetaColumn>,
) {
    if let Some(sc) = clicked_sort {
        if ui.button("Sort Ascending").clicked() {
            state.sort_col = Some(sc);
            state.sort_asc = true;
            ui.close_menu();
        }
        if ui.button("Sort Descending").clicked() {
            state.sort_col = Some(sc);
            state.sort_asc = false;
            ui.close_menu();
        }
        if state.sort_col == Some(sc) && ui.button("Clear Sort").clicked() {
            state.sort_col = None;
            ui.close_menu();
        }
        ui.separator();
    }

    if let Some(mc) = clicked_meta {
        if ui.button(format!("Hide \"{}\"", mc.label())).clicked() {
            config.set_regene_extra_column_visible(mc.to_library_column(), false);
            outcome.config_changed = true;
            ui.close_menu();
        }
        ui.separator();
    }

    render_regene_columns_menu(ui, config, outcome);
}

fn render_regene_columns_menu(
    ui: &mut Ui,
    config: &mut AppConfig,
    outcome: &mut ReGenreRenderOutcome,
) {
    ui.label(
        RichText::new("Extra Metadata Columns")
            .strong()
            .size(11.5)
            .color(text_muted()),
    );
    for &lc in EXTRA_METADATA_COLUMNS {
        let mut visible = config.is_regene_extra_column_visible(lc);
        if ui.checkbox(&mut visible, lc.label()).changed() {
            config.set_regene_extra_column_visible(lc, visible);
            outcome.config_changed = true;
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Show All").clicked() {
            config.show_all_regene_extra_columns();
            outcome.config_changed = true;
        }
        if ui.button("Default").clicked() {
            config.reset_regene_extra_columns();
            outcome.config_changed = true;
            ui.close_menu();
        }
    });
}

fn render_regene_sort_menu(ui: &mut Ui, state: &mut ReGenreViewState) {
    ui.label(
        RichText::new("Sort Re-genre Tracks By")
            .strong()
            .size(11.5)
            .color(text_muted()),
    );
    let mut items: Vec<ReGenreSortColumn> = vec![
        ReGenreSortColumn::Track,
        ReGenreSortColumn::CurrentGenre,
        ReGenreSortColumn::ProposedGenre,
        ReGenreSortColumn::Confidence,
        ReGenreSortColumn::Decision,
    ];
    for &mc in TrackMetaColumn::ALL {
        items.push(ReGenreSortColumn::Meta(mc));
    }
    for col in items {
        let active = state.sort_col == Some(col);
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
                state.sort_col = Some(col);
                state.sort_asc = col.default_asc();
            }
            ui.close_menu();
        }
    }
    if state.sort_col.is_some() {
        ui.separator();
        if ui.button("Clear Sort").clicked() {
            state.sort_col = None;
            ui.close_menu();
        }
    }
}

#[derive(Default)]
pub struct ReGenreRenderOutcome {
    pub filter_changed: bool,
    pub config_changed: bool,
    pub toggle_playlist_panel: bool,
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
                && p.has_proposal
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
                && p.has_proposal
                && !matches!(p.decision, ReGenreDecision::Applied | ReGenreDecision::Matched)
        })
        .collect()
}

fn resolve_any_target_proposals<'a>(
    filtered_proposals: &[&'a ReGenreProposalRow],
    visible_track_ids: &[i64],
    selection: &MultiSelectState,
    playing_track_id: Option<i64>,
) -> Vec<&'a ReGenreProposalRow> {
    if let Some(pid) = playing_track_id {
        if let Some(playing_row) = filtered_proposals
            .iter()
            .copied()
            .find(|p| p.track_id == pid)
        {
            return vec![playing_row];
        }
    }

    let targets = selected_or_focused_track_ids(visible_track_ids, selection);
    filtered_proposals
        .iter()
        .copied()
        .filter(|p| targets.contains(&p.track_id))
        .collect()
}

pub(crate) fn record_last_approved_genre(config: &mut AppConfig, genre: &str) -> bool {
    let trimmed = genre.trim();
    if trimmed.is_empty() {
        return false;
    }
    if config.last_approved_regene_genre.as_deref() == Some(trimmed) {
        return false;
    }
    config.last_approved_regene_genre = Some(trimmed.to_string());
    true
}

fn delete_regene_tracks(
    targets: &[i64],
    filtered_proposals: &[&ReGenreProposalRow],
    visible_track_ids: &[i64],
    state: &mut ReGenreViewState,
    config: &AppConfig,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) {
    if targets.is_empty() {
        return;
    }
    if config.auto_play_next_on_delete {
        if let Some(next_idx) = next_track_index_after_delete(visible_track_ids, targets) {
            if let Some(next_row) = filtered_proposals.get(next_idx) {
                state.selection.handle_row_click(
                    visible_track_ids,
                    next_row.track_id,
                    false,
                    false,
                );
                state.pending_scroll_row = Some(next_idx);
                audio.play_track(
                    next_row.track_id,
                    Path::new(&next_row.file_path),
                    next_row.duration_secs,
                    config.needle_drop_preview,
                );
                let q = filtered_proposals
                    .iter()
                    .filter(|p| !targets.contains(&p.track_id))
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
    }
    if audio
        .current_track_id()
        .is_some_and(|playing_id| targets.contains(&playing_id))
    {
        audio.stop();
    }
    engine.send(EngineCommand::DeleteTracks {
        ids: targets.to_vec(),
        permanent: false,
    });
    for id in targets {
        state.selection.checked_ids.remove(id);
    }
}

fn advance_play_after_regene_decision(
    acted_track_ids: &[i64],
    filtered_proposals: &[&ReGenreProposalRow],
    visible_track_ids: &[i64],
    state: &mut ReGenreViewState,
    config: &AppConfig,
    audio: &mut AudioPlayer,
) {
    if !config.regene_auto_advance_play || acted_track_ids.is_empty() {
        return;
    }

    let Some(last_idx) = filtered_proposals
        .iter()
        .rposition(|p| acted_track_ids.contains(&p.track_id))
    else {
        return;
    };

    if let Some((next_idx, next_row)) = filtered_proposals
        .iter()
        .enumerate()
        .skip(last_idx + 1)
        .find(|(_, p)| !acted_track_ids.contains(&p.track_id))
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
        if acted_track_ids.contains(&playing_id) {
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
    apply_progress: Option<&TaskProgress>,
    counts: &ReGenreCounts,
    proposals: &[ReGenreProposalRow],
    library_genres: &[GenreCount],
    playlists: &[PlaylistSummary],
    active_playlist_name: &str,
    playlist_panel_visible: bool,
    state: &mut ReGenreViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> ReGenreRenderOutcome {
    let mut outcome = ReGenreRenderOutcome::default();
    let in_place = config.is_in_place_mode();
    let is_applying = apply_progress.is_some();
    let is_mutating_files = is_analyzing_audio || is_applying;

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
                if !model_installed {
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
                    outcome.toggle_playlist_panel = true;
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

    // Compute filtered + sorted visible rows early so both the Quick-Assign bar and the table
    // operate on the same active target rows (playing track or selected rows).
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
    let prev_playing_id = audio.current_track_id();
    let mut acted_track_ids: Vec<i64> = Vec::new();
    let mut quick_assign_clicked: Option<String> = None;

    // 2. Review Filter Tabs & Bulk Action Bar
    full_width_card(ui, |ui| {
        let mut apply_clicked = false;
        let mut keep_all_clicked = false;
        let mut approve_all_clicked = false;
        let mut approve_50_clicked = false;
        let is_pending_tab =
            !config.regene_show_all_library_tracks && state.filter == ReGenreFilter::Pending;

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
                    let active = !config.regene_show_all_library_tracks && state.filter == f;
                    if styled_tab_button(ui, active, &label, text_primary()).clicked() {
                        state.filter = f;
                        if config.regene_show_all_library_tracks {
                            config.regene_show_all_library_tracks = false;
                            outcome.config_changed = true;
                        }
                        outcome.filter_changed = true;
                    }
                }
                ui.separator();
                let all_lbl = format!("📚 All Library Tracks ({})", counts.total_library_tracks);
                if styled_tab_button(
                    ui,
                    config.regene_show_all_library_tracks,
                    &all_lbl,
                    accent_cyan(),
                )
                .on_hover_text(
                    "Show all library tracks (including unanalyzed tracks) with Re-genre status, or click any status tab to show only proposals",
                )
                .clicked()
                {
                    config.regene_show_all_library_tracks = !config.regene_show_all_library_tracks;
                    outcome.config_changed = true;
                    outcome.filter_changed = true;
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
                    !is_mutating_files
                        && counts.approved > 0
                        && (in_place || config.output_dir.is_some()),
                    |ui| {
                        let apply_lbl = if let Some(tp) = apply_progress {
                            format!("Applying… ({}/{})", tp.completed, tp.total)
                        } else if in_place {
                            format!("✓ Write Approved Tags In-Place ({})", counts.approved)
                        } else {
                            format!("✓ Apply Approved Changes ({})", counts.approved)
                        };
                        let apply_tip = if is_applying {
                            "Applying approved Re-genre tag/move changes..."
                        } else if is_analyzing_audio {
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

        if let Some(tp) = apply_progress {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(format!(
                        "{} ({}/{})",
                        tp.kind.label(),
                        tp.completed,
                        tp.total
                    ))
                    .strong()
                    .size(12.5)
                    .color(accent_cyan()),
                );
                if !tp.current_item.is_empty() {
                    ui.label(
                        RichText::new(format!("• {}", tp.current_item))
                            .size(12.0)
                            .color(text_muted()),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(RichText::new("Cancel").color(accent_red()))
                        .on_hover_text("Stop applying remaining Re-genre changes")
                        .clicked()
                    {
                        engine.send(EngineCommand::CancelCurrentPass);
                    }
                });
            });
            ui.add_space(3.0);
            let frac = tp.fraction();
            ui.add(
                ProgressBar::new(frac)
                    .fill(accent_emerald())
                    .text(format!("{:.0}% - {}", frac * 100.0, tp.detail))
                    .desired_height(16.0),
            );
        }

        ui.add_space(5.0);
        toolbar_wrapped(ui, |ui| {
            let search_hint = if config.regene_show_all_library_tracks {
                "Search all tracks by track, artist, title or genre… (F3)"
            } else {
                "Search proposals by track, artist, title or genre… (F3)"
            };
            prominent_search_bar(
                ui,
                "regene_search",
                &mut state.search,
                search_hint,
                &mut state.focus_search_requested,
                240.0,
                380.0,
            );
            if config.regene_show_all_library_tracks {
                ui.separator();
                ui.label(RichText::new("Genre:").size(12.0).color(text_muted()));
                let selected_genre_lbl = state
                    .all_tracks_genre_filter
                    .as_deref()
                    .unwrap_or("All Genres");
                let prev_genre = state.all_tracks_genre_filter.clone();
                egui::ComboBox::from_id_salt("regene_all_tracks_genre_filter")
                    .selected_text(selected_genre_lbl)
                    .width(165.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.all_tracks_genre_filter,
                            None,
                            format!("All Genres ({})", counts.total_library_tracks),
                        );
                        if !library_genres
                            .iter()
                            .any(|g| g.genre.eq_ignore_ascii_case("UNKNOWN"))
                        {
                            ui.selectable_value(
                                &mut state.all_tracks_genre_filter,
                                Some("UNKNOWN".to_string()),
                                "UNKNOWN (Untagged)",
                            );
                        }
                        for g in library_genres {
                            ui.selectable_value(
                                &mut state.all_tracks_genre_filter,
                                Some(g.genre.clone()),
                                format!("{} ({})", g.genre, g.count),
                            );
                        }
                    });
                if state.all_tracks_genre_filter != prev_genre {
                    outcome.filter_changed = true;
                }
                if state.all_tracks_genre_filter.is_some()
                    && ui
                        .small_button("✕")
                        .on_hover_text("Clear genre filter (show all genres)")
                        .clicked()
                {
                    state.all_tracks_genre_filter = None;
                    outcome.filter_changed = true;
                }
            }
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
            let sort_btn_lbl = if let Some(sc) = state.sort_col {
                let arrow = if state.sort_asc { "▲" } else { "▼" };
                format!("Sort: {} {arrow}", sc.label())
            } else {
                "Sort ▾".to_string()
            };
            ui.menu_button(sort_btn_lbl, |ui| {
                render_regene_sort_menu(ui, state);
            });
            let extra_cnt = config.visible_regene_extra_columns().len();
            let col_btn_lbl = if extra_cnt > 0 {
                format!("Columns (+{extra_cnt})")
            } else {
                "Columns ▾".to_string()
            };
            ui.menu_button(col_btn_lbl, |ui| {
                render_regene_columns_menu(ui, config, &mut outcome);
            });
            if ui
                .button("? Shortcuts")
                .on_hover_text("Show DJ keyboard shortcuts")
                .clicked()
            {
                state.show_shortcuts_help = !state.show_shortcuts_help;
            }
        });

        // Customizable Quick-Assign Genre Pill Bar
        ui.add_space(5.0);
        let quick_targets = resolve_any_target_proposals(
            &filtered_proposals,
            &visible_track_ids,
            &state.selection,
            audio.current_track_id(),
        );
        let can_instant_assign = !is_mutating_files
            && !quick_targets.is_empty()
            && (in_place || config.output_dir.is_some());
        let mut remove_idx: Option<usize> = None;
        let mut swap_indices: Option<(usize, usize)> = None;

        toolbar_wrapped(ui, |ui| {
            ui.label(RichText::new("Quick Assign:").size(12.0).color(text_muted()));
            if config.regene_quick_genre_pills.is_empty() {
                ui.label(
                    RichText::new("Add genres for 1-click tag + move assignment")
                        .size(11.5)
                        .color(text_muted()),
                );
            } else {
                let total_pills = config.regene_quick_genre_pills.len();
                let current_p = palette();
                for (idx, pill_genre) in config.regene_quick_genre_pills.iter().enumerate() {
                    let col = genre_color(pill_genre);
                    let (fill, border, text_col) = status_pill_colors(current_p, col);
                    let tip = if is_mutating_files {
                        "Wait for active audio analysis / apply pass to finish before assigning tracks".to_string()
                    } else if quick_targets.is_empty() {
                        "Play or select a track in the list first, then click a genre pill to tag and move it".to_string()
                    } else if in_place {
                        format!(
                            "Instantly write \"{pill_genre}\" genre tag to {} track(s) in place (Right-click to reorder/remove)",
                            quick_targets.len()
                        )
                    } else {
                        format!(
                            "Instantly tag as \"{pill_genre}\" and move {} track(s) to MUSIC\\{pill_genre}\\ (Right-click to reorder/remove)",
                            quick_targets.len()
                        )
                    };

                    let pill_resp = ui
                        .add_enabled(
                            can_instant_assign,
                            egui::Button::new(
                                RichText::new(pill_genre)
                                    .size(11.5)
                                    .strong()
                                    .color(text_col),
                            )
                            .fill(fill)
                            .stroke(Stroke::new(1.0_f32, border))
                            .rounding(Rounding::same(12.0))
                            .wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .on_hover_text(tip);

                    if pill_resp.clicked() {
                        quick_assign_clicked = Some(pill_genre.clone());
                    }
                    pill_resp.context_menu(|ui| {
                        if idx > 0 && ui.button("⬅ Move Left").clicked() {
                            swap_indices = Some((idx, idx - 1));
                            ui.close_menu();
                        }
                        if idx + 1 < total_pills && ui.button("➡ Move Right").clicked() {
                            swap_indices = Some((idx, idx + 1));
                            ui.close_menu();
                        }
                        if ui.button("✕ Remove from Quick Assign").clicked() {
                            remove_idx = Some(idx);
                            ui.close_menu();
                        }
                    });

                    if state.quick_pills_edit_mode
                        && ui
                            .small_button(RichText::new("✕").size(10.5).color(text_muted()))
                            .on_hover_text(format!("Remove \"{pill_genre}\" from Quick Assign"))
                            .clicked()
                    {
                        remove_idx = Some(idx);
                    }
                }
            }

            if ui
                .small_button("+ Add Genre…")
                .on_hover_text("Add any genre button to the Re-genre Quick Assign bar")
                .clicked()
            {
                state.add_quick_pill_open = true;
                state.add_quick_pill_input.clear();
                state.add_quick_pill_just_opened = true;
            }
            if !config.regene_quick_genre_pills.is_empty() {
                let edit_lbl = if state.quick_pills_edit_mode {
                    "Done"
                } else {
                    "Edit"
                };
                if ui
                    .small_button(edit_lbl)
                    .on_hover_text("Toggle inline remove buttons on Quick Assign pills")
                    .clicked()
                {
                    state.quick_pills_edit_mode = !state.quick_pills_edit_mode;
                }
            }
        });

        if let Some((a, b)) = swap_indices {
            config.regene_quick_genre_pills.swap(a, b);
            outcome.config_changed = true;
        }
        if let Some(idx) = remove_idx {
            config.regene_quick_genre_pills.remove(idx);
            if config.regene_quick_genre_pills.is_empty() {
                state.quick_pills_edit_mode = false;
            }
            outcome.config_changed = true;
        }
    });

    ui.add_space(6.0);

    if let Some(chosen_genre) = quick_assign_clicked {
        let targets = resolve_any_target_proposals(
            &filtered_proposals,
            &visible_track_ids,
            &state.selection,
            audio.current_track_id(),
        );
        if !targets.is_empty() {
            let mut target_track_ids = Vec::new();
            let mut target_prop_ids = Vec::new();
            let mut seen_tracks = BTreeSet::new();
            for p in &targets {
                target_prop_ids.push(p.id);
                if seen_tracks.insert(p.track_id) {
                    target_track_ids.push(p.track_id);
                }
            }

            if record_last_approved_genre(config, &chosen_genre) {
                outcome.config_changed = true;
            }
            config.record_recent_genre(&chosen_genre);
            outcome.config_changed = true;

            advance_play_after_regene_decision(
                &target_track_ids,
                &filtered_proposals,
                &visible_track_ids,
                state,
                config,
                audio,
            );
            if audio
                .current_track_id()
                .is_some_and(|cid| target_track_ids.contains(&cid))
            {
                audio.stop();
            }

            engine.send(EngineCommand::InstantReGenreAssign {
                track_ids: target_track_ids.clone(),
                new_genre: chosen_genre,
            });
            for tid in &target_track_ids {
                state.selection.checked_ids.remove(tid);
            }
        }
    }

    // DJ Keyboard Controls (matching Library shortcuts when no text box or modal holds focus)
    let modal_open = !state.override_target_proposal_ids.is_empty()
        || !state.override_target_track_ids.is_empty()
        || state.add_quick_pill_open
        || state.tag_editor.is_some()
        || state.context_menu.is_some();
    if !ui.ctx().wants_keyboard_input()
        && !modal_open
        && !crate::theme::is_set_builder_focused(ui.ctx())
    {
        let (shift, ctrl, alt) = ui.input(|i| {
            (
                i.modifiers.shift,
                i.modifiers.ctrl || i.modifiers.command,
                i.modifiers.alt,
            )
        });
        let plain_key = !ctrl && !alt;

        // 1. Focus navigation: Up / W (-1), Down / S (+1), PageUp / PageDown, Home / End
        let nav_step: Option<(usize, i64)> = if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowDown) || (plain_key && i.key_pressed(egui::Key::S))
        }) {
            state.selection.step_focus(&visible_track_ids, 1, shift)
        } else if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowUp) || (plain_key && i.key_pressed(egui::Key::W))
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

        // 4. Seek & Transport: Left/A (-10s / -30s), Right/D (+10s / +30s), Shift+0-9 needle drop, M mute
        let big_jump = if shift { 30.0 } else { 10.0 };
        if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowRight) || (plain_key && i.key_pressed(egui::Key::D))
        }) {
            audio.seek_relative(big_jump);
        }
        if ui.input(|i| {
            i.key_pressed(egui::Key::ArrowLeft) || (plain_key && i.key_pressed(egui::Key::A))
        }) {
            audio.seek_relative(-big_jump);
        }
        if let Some(frac) = shift_digit_seek_fraction(ui) {
            audio.seek_fraction(frac);
        }
        if plain_key && ui.input(|i| i.key_pressed(egui::Key::M)) {
            audio.toggle_mute();
        }

        // 5. Curation & Search: X checkbox, G Override Genre, E Edit Tags, Delete recycle, P Set, Ctrl+F/Slash, Ctrl+A, Esc
        if plain_key && ui.input(|i| i.key_pressed(egui::Key::X)) {
            state.selection.toggle_highlighted_checked();
        }
        if ctrl && ui.input(|i| i.key_pressed(egui::Key::A)) {
            state.selection.select_all_checked(&visible_track_ids);
        }
        if (ctrl && ui.input(|i| i.key_pressed(egui::Key::F)))
            || (plain_key && !shift && ui.input(|i| i.key_pressed(egui::Key::Slash)))
        {
            state.focus_search_requested = true;
        }
        if shift && !ctrl && !alt && ui.input(|i| i.key_pressed(egui::Key::Slash)) {
            state.show_shortcuts_help = !state.show_shortcuts_help;
        }
        if plain_key && ui.input(|i| i.key_pressed(egui::Key::Y)) {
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
                    if record_last_approved_genre(config, &p.proposed_genre) {
                        outcome.config_changed = true;
                    }
                    acted_track_ids.push(p.track_id);
                }
            }
        }
        if plain_key && ui.input(|i| i.key_pressed(egui::Key::K)) {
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
                    acted_track_ids.push(p.track_id);
                }
            }
        }
        if plain_key && ui.input(|i| i.key_pressed(egui::Key::O) || i.key_pressed(egui::Key::G)) {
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
                state.override_target_track_ids.clear();
                state.override_just_opened = true;
            } else if !is_mutating_files && (in_place || config.output_dir.is_some()) {
                let any_targets = resolve_any_target_proposals(
                    &filtered_proposals,
                    &visible_track_ids,
                    &state.selection,
                    audio.current_track_id(),
                );
                if let Some(first) = any_targets.first() {
                    state.override_genre_input = if first.has_proposal {
                        first.proposed_genre.clone()
                    } else if first.current_genre == "UNKNOWN" {
                        String::new()
                    } else {
                        first.current_genre.clone()
                    };
                    state.override_target_proposal_ids.clear();
                    state.override_target_track_ids =
                        any_targets.iter().map(|p| p.track_id).collect();
                    state.override_just_opened = true;
                }
            }
        }
        if plain_key && ui.input(|i| i.key_pressed(egui::Key::E)) {
            let targets = selected_or_focused_track_ids(&visible_track_ids, &state.selection);
            if !targets.is_empty() {
                outcome.edit_tags_track_ids = targets;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
            let targets = selected_or_focused_track_ids(&visible_track_ids, &state.selection);
            delete_regene_tracks(
                &targets,
                &filtered_proposals,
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
        if plain_key && ui.input(|i| i.key_pressed(egui::Key::P)) {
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
            let msg = if config.regene_show_all_library_tracks {
                if (!proposals.is_empty() && !search_needle.is_empty())
                    || state.all_tracks_genre_filter.is_some()
                {
                    "No library tracks match your search or genre filter.".to_string()
                } else {
                    "No library tracks found yet. Scan a folder first to index tracks.".to_string()
                }
            } else if !proposals.is_empty() && !search_needle.is_empty() {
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

        let visible_extra_cols: Vec<TrackMetaColumn> = config
            .visible_regene_extra_columns()
            .into_iter()
            .filter_map(TrackMetaColumn::from_library_column)
            .collect();
        let col_mask: u64 = visible_extra_cols
            .iter()
            .fold(0u32, |acc, c| acc | c.to_library_column().bit())
            as u64;

        full_width_card(ui, |ui| {
            let table_avail_w = ui.available_width();
            let mut col_specs = Vec::with_capacity(6 + visible_extra_cols.len());
            col_specs.push(TableColumnSpec {
                fixed: true,
                default_w: 28.0,
                min_w: 28.0,
                flex: 0.0,
            });
            col_specs.push(TableColumnSpec {
                fixed: false,
                default_w: 320.0,
                min_w: 200.0,
                flex: 3.6,
            });
            col_specs.push(TableColumnSpec {
                fixed: false,
                default_w: 112.0,
                min_w: 76.0,
                flex: 1.0,
            });
            col_specs.push(TableColumnSpec {
                fixed: false,
                default_w: 195.0,
                min_w: 130.0,
                flex: 1.8,
            });
            col_specs.push(TableColumnSpec {
                fixed: false,
                default_w: 102.0,
                min_w: 82.0,
                flex: 0.5,
            });
            for &mc in &visible_extra_cols {
                col_specs.push(mc.column_spec());
            }
            col_specs.push(TableColumnSpec {
                fixed: false,
                default_w: 185.0,
                min_w: 155.0,
                flex: 0.5,
            });
            let (fitted, reset_cols) = adaptive_table_prepare(
                ui,
                "regene_adaptive_cols",
                col_mask,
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
                                resp.context_menu(|ui| {
                                    render_regene_header_menu(
                                        ui,
                                        config,
                                        state,
                                        &mut outcome,
                                        None,
                                        None,
                                    );
                                });
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    config,
                                    state,
                                    &mut outcome,
                                    ReGenreSortColumn::Track,
                                    None,
                                    "Track (click to play / stop)",
                                );
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    config,
                                    state,
                                    &mut outcome,
                                    ReGenreSortColumn::CurrentGenre,
                                    None,
                                    "Current Genre",
                                );
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    config,
                                    state,
                                    &mut outcome,
                                    ReGenreSortColumn::ProposedGenre,
                                    None,
                                    "Proposed Genre & Runner-ups",
                                );
                            });
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    config,
                                    state,
                                    &mut outcome,
                                    ReGenreSortColumn::Confidence,
                                    None,
                                    "Confidence",
                                );
                            });
                            for &mc in &visible_extra_cols {
                                header.col(|ui| {
                                    render_regene_sort_header(
                                        ui,
                                        config,
                                        state,
                                        &mut outcome,
                                        ReGenreSortColumn::Meta(mc),
                                        Some(mc),
                                        mc.label(),
                                    );
                                });
                            }
                            header.col(|ui| {
                                render_regene_sort_header(
                                    ui,
                                    config,
                                    state,
                                    &mut outcome,
                                    ReGenreSortColumn::Decision,
                                    None,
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
                                                    .sense(egui::Sense::click_and_drag()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(if is_playing_row {
                                                format!(
                                                    "Click to stop • Drag to Set Builder • {}",
                                                    p.file_path
                                                )
                                            } else {
                                                format!(
                                                    "Click to play • Drag to Set Builder • {}",
                                                    p.file_path
                                                )
                                            });

                                        if resp.drag_started() {
                                            let drag_ids = if state.selection.is_checked(p.track_id)
                                                && state.selection.checked_ids.len() > 1
                                            {
                                                visible_track_ids
                                                    .iter()
                                                    .copied()
                                                    .filter(|id| state.selection.is_checked(*id))
                                                    .collect()
                                            } else if state.selection.is_highlighted(p.track_id)
                                                && state.selection.highlighted_ids.len() > 1
                                            {
                                                visible_track_ids
                                                    .iter()
                                                    .copied()
                                                    .filter(|id| state.selection.is_highlighted(*id))
                                                    .collect()
                                            } else {
                                                vec![p.track_id]
                                            };
                                            start_track_drag(ui.ctx(), drag_ids, &label);
                                        }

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
                                                ("regene_scrub", p.track_id),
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
                                    if !p.has_proposal {
                                        ui.label(
                                            RichText::new("Not analyzed")
                                                .size(row_font)
                                                .color(text_muted()),
                                        );
                                    } else {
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
                                                    format!(
                                                        "{} {:.0}%",
                                                        r.genre,
                                                        r.confidence * 100.0
                                                    )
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
                                    }
                                });

                                row.col(|ui| {
                                    if !p.has_proposal {
                                        ui.label(
                                            RichText::new("--")
                                                .size(row_font)
                                                .color(text_muted()),
                                        );
                                    } else {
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
                                    }
                                });

                                if !visible_extra_cols.is_empty() {
                                    let meta = TrackMetaView::from_regene(p);
                                    for &mc in &visible_extra_cols {
                                        row.col(|ui| {
                                            render_meta_cell(
                                                ui, &meta, mc, in_place, None, row_font, sub_font,
                                            );
                                        });
                                    }
                                }

                                row.col(|ui| {
                                    let can_assign_now = !is_mutating_files
                                        && (in_place || config.output_dir.is_some());
                                    if !p.has_proposal {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("Not analyzed")
                                                    .size(sub_font)
                                                    .color(text_muted()),
                                            );
                                            if ui
                                                .add_enabled(
                                                    can_assign_now,
                                                    egui::Button::new(
                                                        RichText::new("Assign…")
                                                            .color(accent_cyan()),
                                                    )
                                                    .small(),
                                                )
                                                .on_hover_text(
                                                    "Assign genre tag & move track (O / G)",
                                                )
                                                .clicked()
                                            {
                                                state.override_target_proposal_ids.clear();
                                                state.override_target_track_ids = vec![p.track_id];
                                                state.override_just_opened = true;
                                                state.override_genre_input =
                                                    if p.current_genre == "UNKNOWN" {
                                                        String::new()
                                                    } else {
                                                        p.current_genre.clone()
                                                    };
                                            }
                                        });
                                    } else {
                                        match &p.decision {
                                            ReGenreDecision::Applied => {
                                                if config.regene_show_all_library_tracks {
                                                    ui.horizontal(|ui| {
                                                        status_pill(
                                                            ui,
                                                            "Applied",
                                                            accent_emerald(),
                                                        );
                                                        if ui
                                                            .add_enabled(
                                                                can_assign_now,
                                                                egui::Button::new(
                                                                    RichText::new("Assign…")
                                                                        .color(accent_cyan()),
                                                                )
                                                                .small(),
                                                            )
                                                            .on_hover_text(
                                                                "Re-assign genre tag & move track (O / G)",
                                                            )
                                                            .clicked()
                                                        {
                                                            state
                                                                .override_target_proposal_ids
                                                                .clear();
                                                            state.override_target_track_ids =
                                                                vec![p.track_id];
                                                            state.override_just_opened = true;
                                                            state.override_genre_input =
                                                                p.proposed_genre.clone();
                                                        }
                                                    });
                                                } else {
                                                    status_pill(ui, "Applied", accent_emerald());
                                                }
                                            }
                                            ReGenreDecision::Matched => {
                                                if config.regene_show_all_library_tracks {
                                                    ui.horizontal(|ui| {
                                                        status_pill(ui, "Matched", accent_cyan());
                                                        if ui
                                                            .add_enabled(
                                                                can_assign_now,
                                                                egui::Button::new(
                                                                    RichText::new("Assign…")
                                                                        .color(accent_cyan()),
                                                                )
                                                                .small(),
                                                            )
                                                            .on_hover_text(
                                                                "Re-assign genre tag & move track (O / G)",
                                                            )
                                                            .clicked()
                                                        {
                                                            state
                                                                .override_target_proposal_ids
                                                                .clear();
                                                            state.override_target_track_ids =
                                                                vec![p.track_id];
                                                            state.override_just_opened = true;
                                                            state.override_genre_input =
                                                                p.current_genre.clone();
                                                        }
                                                    });
                                                } else {
                                                    status_pill(ui, "Matched", accent_cyan());
                                                }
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
                                                    engine.send(
                                                        EngineCommand::SetReGenreDecision {
                                                            proposal_id: p.id,
                                                            decision: ReGenreDecision::Approved,
                                                        },
                                                    );
                                                    if record_last_approved_genre(
                                                        config,
                                                        &p.proposed_genre,
                                                    ) {
                                                        outcome.config_changed = true;
                                                    }
                                                    acted_track_ids.push(p.track_id);
                                                }
                                                if ui
                                                    .small_button(
                                                        RichText::new("Override…")
                                                            .color(accent_cyan()),
                                                    )
                                                    .on_hover_text(
                                                        "Override with custom genre (O / G)",
                                                    )
                                                    .clicked()
                                                {
                                                    state.override_target_proposal_ids = vec![p.id];
                                                    state.override_target_track_ids.clear();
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
                                                    engine.send(
                                                        EngineCommand::SetReGenreDecision {
                                                            proposal_id: p.id,
                                                            decision: ReGenreDecision::KeptOriginal,
                                                        },
                                                    );
                                                    acted_track_ids.push(p.track_id);
                                                }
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
                col_mask,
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
                            && pr.has_proposal
                            && !matches!(
                                pr.decision,
                                ReGenreDecision::Applied | ReGenreDecision::Matched
                            )
                    })
                    .map(|pr| pr.id)
                    .collect();

                let primary_label = regene_track_display_label(primary);
                let primary_proposed_genre = if primary.has_proposal {
                    match &primary.decision {
                        ReGenreDecision::Overridden(c) => c.clone(),
                        _ => primary.proposed_genre.clone(),
                    }
                } else if primary.current_genre == "UNKNOWN" {
                    String::new()
                } else {
                    primary.current_genre.clone()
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

    // Override / Assign Genre Modal with live type-to-autocomplete dropdown (single or bulk via G / O)
    if !state.override_target_proposal_ids.is_empty() || !state.override_target_track_ids.is_empty()
    {
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            state.override_target_proposal_ids.clear();
            state.override_target_track_ids.clear();
        } else {
            let is_instant_assign = state.override_target_proposal_ids.is_empty();
            let genre_engine = GenreEngine::new(&config.genre_aliases);
            let mut all_genres: BTreeSet<String> = genre_engine.known_genres().into_iter().collect();
            for g in library_genres {
                if !g.genre.is_empty() && g.genre != "UNKNOWN" && g.genre != "DUPES" {
                    all_genres.insert(g.genre.clone());
                }
            }
            all_genres.insert("LOOPS".to_string());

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

            let target_count = if is_instant_assign {
                state.override_target_track_ids.len()
            } else {
                state.override_target_proposal_ids.len()
            };
            let win_title = if is_instant_assign {
                "Assign Genre"
            } else {
                "Override Proposed Genre"
            };
            egui::Window::new(win_title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(280.0);
                    ui.label(if target_count > 1 {
                        if in_place {
                            format!("Enter or pick genre tag for {target_count} selected tracks:")
                        } else {
                            format!(
                                "Enter or pick genre folder for {target_count} selected tracks:"
                            )
                        }
                    } else if in_place {
                        "Enter or pick the correct genre tag:".to_string()
                    } else {
                        "Enter or pick the correct genre folder:".to_string()
                    });

                    let mut input_out = egui::TextEdit::singleline(&mut state.override_genre_input)
                        .hint_text("Type to search genres…")
                        .desired_width(280.0)
                        .show(ui);
                    if state.override_just_opened {
                        let char_len = state.override_genre_input.chars().count();
                        let range = egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(char_len),
                        );
                        input_out.state.cursor.set_char_range(Some(range));
                        input_out.state.store(ui.ctx(), input_out.response.id);
                        input_out.response.request_focus();
                        state.override_just_opened = false;
                    }
                    let input_resp = input_out.response;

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
                        let submit_lbl = if is_instant_assign {
                            "Assign Genre"
                        } else {
                            "Save Override"
                        };
                        let clicked = ui
                            .add_enabled(can_apply, egui::Button::new(submit_lbl))
                            .clicked();
                        if can_apply && (clicked || submitted_enter) {
                            let chosen = state.override_genre_input.trim().to_string();
                            if is_instant_assign {
                                let target_tids = state.override_target_track_ids.clone();
                                let _ = record_last_approved_genre(config, &chosen);
                                config.record_recent_genre(&chosen);
                                outcome.config_changed = true;

                                advance_play_after_regene_decision(
                                    &target_tids,
                                    &filtered_proposals,
                                    &visible_track_ids,
                                    state,
                                    config,
                                    audio,
                                );
                                if audio
                                    .current_track_id()
                                    .is_some_and(|cid| target_tids.contains(&cid))
                                {
                                    audio.stop();
                                }
                                engine.send(EngineCommand::InstantReGenreAssign {
                                    track_ids: target_tids.clone(),
                                    new_genre: chosen,
                                });
                                for tid in &target_tids {
                                    state.selection.checked_ids.remove(tid);
                                }
                            } else {
                                for &proposal_id in &state.override_target_proposal_ids {
                                    engine.send(EngineCommand::SetReGenreDecision {
                                        proposal_id,
                                        decision: ReGenreDecision::Overridden(chosen.clone()),
                                    });
                                    if let Some(tid) = filtered_proposals
                                        .iter()
                                        .find(|p| p.id == proposal_id)
                                        .map(|p| p.track_id)
                                    {
                                        acted_track_ids.push(tid);
                                    }
                                }
                                if record_last_approved_genre(config, &chosen) {
                                    outcome.config_changed = true;
                                }
                            }
                            state.override_target_proposal_ids.clear();
                            state.override_target_track_ids.clear();
                        }
                        if ui.button("Cancel").clicked() {
                            state.override_target_proposal_ids.clear();
                            state.override_target_track_ids.clear();
                        }
                    });
                });
        }
    }

    if state.add_quick_pill_open {
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            state.add_quick_pill_open = false;
        } else {
            let genre_engine = GenreEngine::new(&config.genre_aliases);
            let mut all_genres: BTreeSet<String> = genre_engine.known_genres().into_iter().collect();
            for g in library_genres {
                if !g.genre.is_empty()
                    && g.genre != "UNKNOWN"
                    && g.genre != "DUPES"
                    && g.genre != "ERRORED"
                    && g.genre != "LOOPS"
                    && g.genre != "AI_GENERATED"
                {
                    all_genres.insert(g.genre.clone());
                }
            }
            let needle = state.add_quick_pill_input.trim().to_lowercase();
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

            egui::Window::new("Add Quick-Assign Genre Pill")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(290.0);
                    ui.label("Search or type any genre name to add to Quick Assign:");
                    let mut add_out = egui::TextEdit::singleline(&mut state.add_quick_pill_input)
                        .hint_text("Type to search or add custom genre...")
                        .desired_width(280.0)
                        .show(ui);
                    if state.add_quick_pill_just_opened {
                        let char_len = state.add_quick_pill_input.chars().count();
                        let range = egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(char_len),
                        );
                        add_out.state.cursor.set_char_range(Some(range));
                        add_out.state.store(ui.ctx(), add_out.response.id);
                        add_out.response.request_focus();
                        state.add_quick_pill_just_opened = false;
                    }
                    let submitted_enter = add_out.response.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !state.add_quick_pill_input.trim().is_empty();

                    let mut add_chosen: Option<String> = None;
                    egui::Frame::none()
                        .fill(bg_elevated())
                        .stroke(Stroke::new(1.0_f32, border_subtle()))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::same(6.0))
                        .show(ui, |ui| {
                            ui.set_min_width(268.0);
                            if filtered.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "Will add custom genre button \"{}\"",
                                        state.add_quick_pill_input.trim()
                                    ))
                                    .size(11.5)
                                    .color(accent_amber()),
                                );
                            } else {
                                ScrollArea::vertical()
                                    .id_salt("regene_add_quick_pill_scroll")
                                    .max_height(170.0)
                                    .show(ui, |ui| {
                                        for g in &filtered {
                                            let already = config
                                                .regene_quick_genre_pills
                                                .iter()
                                                .any(|p| p.eq_ignore_ascii_case(g));
                                            let label = if already {
                                                format!("✓ {g} (in bar)")
                                            } else {
                                                g.clone()
                                            };
                                            if ui.selectable_label(already, label).clicked() {
                                                add_chosen = Some(g.clone());
                                            }
                                        }
                                    });
                            }
                        });

                    if let Some(chosen) = add_chosen {
                        if !config
                            .regene_quick_genre_pills
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&chosen))
                        {
                            config.regene_quick_genre_pills.push(chosen);
                            outcome.config_changed = true;
                        }
                        state.add_quick_pill_open = false;
                    }

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let typed = state.add_quick_pill_input.trim().to_string();
                        let can_add_typed = !typed.is_empty()
                            && !config
                                .regene_quick_genre_pills
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(&typed));
                        let add_clicked = ui
                            .add_enabled(can_add_typed, egui::Button::new("Add Genre"))
                            .clicked();
                        if can_add_typed && (add_clicked || submitted_enter) {
                            config.regene_quick_genre_pills.push(typed);
                            outcome.config_changed = true;
                            state.add_quick_pill_open = false;
                        }
                        if !library_genres.is_empty()
                            && ui
                                .button("Seed Top 6 from Library")
                                .on_hover_text("Add your top library genres into the Quick Assign bar")
                                .clicked()
                        {
                            for g in library_genres.iter().filter(|g| {
                                !g.genre.is_empty()
                                    && g.genre != "UNKNOWN"
                                    && g.genre != "DUPES"
                                    && g.genre != "ERRORED"
                                    && g.genre != "LOOPS"
                                    && g.genre != "AI_GENERATED"
                            }) {
                                if config.regene_quick_genre_pills.len() >= 12 {
                                    break;
                                }
                                if !config
                                    .regene_quick_genre_pills
                                    .iter()
                                    .any(|p| p.eq_ignore_ascii_case(&g.genre))
                                {
                                    config.regene_quick_genre_pills.push(g.genre.clone());
                                    outcome.config_changed = true;
                                }
                            }
                            state.add_quick_pill_open = false;
                        }
                        if ui.button("Close").clicked() {
                            state.add_quick_pill_open = false;
                        }
                    });
                });
        }
    }

    let ctx_acted = render_regene_context_menu(
        ui.ctx(),
        config,
        model_installed,
        is_busy,
        is_mutating_files,
        playlists,
        active_playlist_name,
        &filtered_proposals,
        &visible_track_ids,
        state,
        audio,
        engine,
        &mut outcome,
    );
    acted_track_ids.extend(ctx_acted);

    advance_play_after_regene_decision(
        &acted_track_ids,
        &filtered_proposals,
        &visible_track_ids,
        state,
        config,
        audio,
    );

    let now_playing = audio.current_track_id();
    if let Some(cid) = now_playing {
        let queue_sig = (
            filtered_proposals.len(),
            filtered_proposals.first().map(|p| p.track_id),
            filtered_proposals.last().map(|p| p.track_id),
            state.sort_col,
            state.sort_asc,
            config.regene_show_all_library_tracks,
        );
        if visible_track_ids.contains(&cid)
            && (now_playing != prev_playing_id
                || audio.queue_source() != Some(PlaybackSource::ReGenre)
                || state.last_queue_signature != Some(queue_sig))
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
            state.last_queue_signature = Some(queue_sig);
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
    config: &mut AppConfig,
    model_installed: bool,
    is_busy: bool,
    is_analyzing_audio: bool,
    playlists: &[PlaylistSummary],
    active_playlist_name: &str,
    filtered_proposals: &[&ReGenreProposalRow],
    visible_track_ids: &[i64],
    state: &mut ReGenreViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut ReGenreRenderOutcome,
) -> Vec<i64> {
    let mut acted_track_ids = Vec::new();
    let Some(mut menu) = state.context_menu.take() else {
        return acted_track_ids;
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
            context_menu_frame().show(ui, |ui| {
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
                        .color(text_primary()),
                );
                ui.add_space(4.0);

                // --- Section 1: Re-genre Decisions ---
                if !menu.target_proposal_ids.is_empty() {
                    let approve_lbl = if menu.target_proposal_ids.len() > 1 {
                        format!("Approve Proposed ({})", menu.target_proposal_ids.len())
                    } else {
                        format!("Approve -> {}", menu.primary_proposed_genre)
                    };
                    if ui.selectable_label(false, approve_lbl).clicked() {
                            for &pid in &menu.target_proposal_ids {
                                engine.send(EngineCommand::SetReGenreDecision {
                                    proposal_id: pid,
                                    decision: ReGenreDecision::Approved,
                                });
                                if let Some(tid) = filtered_proposals
                                    .iter()
                                    .find(|p| p.id == pid)
                                    .map(|p| p.track_id)
                                {
                                    acted_track_ids.push(tid);
                                }
                            }
                            if menu.target_proposal_ids.len() == 1
                                && record_last_approved_genre(config, &menu.primary_proposed_genre)
                            {
                                outcome.config_changed = true;
                            }
                            close_menu = true;
                        }

                        if let Some(last_genre) = config.last_approved_regene_genre.clone() {
                            if ui
                                .selectable_label(false, format!("Use Last Approved -> {last_genre}"))
                                .clicked()
                            {
                                let decision = if menu.target_proposal_ids.len() == 1
                                    && last_genre.eq_ignore_ascii_case(&menu.primary_proposed_genre)
                                {
                                    ReGenreDecision::Approved
                                } else {
                                    ReGenreDecision::Overridden(last_genre.clone())
                                };
                                for &pid in &menu.target_proposal_ids {
                                    engine.send(EngineCommand::SetReGenreDecision {
                                        proposal_id: pid,
                                        decision: decision.clone(),
                                    });
                                    if let Some(tid) = filtered_proposals
                                        .iter()
                                        .find(|p| p.id == pid)
                                        .map(|p| p.track_id)
                                    {
                                        acted_track_ids.push(tid);
                                    }
                                }
                                close_menu = true;
                            }
                        }

                        if ui
                            .selectable_label(false, "Override Genre... (O / G)")
                            .clicked()
                        {
                            state.override_genre_input = menu.primary_proposed_genre.clone();
                            state.override_target_proposal_ids = menu.target_proposal_ids.clone();
                            state.override_target_track_ids.clear();
                            state.override_just_opened = true;
                            close_menu = true;
                        }

                        if menu.target_proposal_ids.len() == 1 {
                            for (rg, conf) in &menu.primary_runner_ups {
                                let lbl = format!("Use \"{rg}\" ({:.0}%)", conf * 100.0);
                                if ui.selectable_label(false, lbl).clicked() {
                                    let pid = menu.target_proposal_ids[0];
                                    engine.send(EngineCommand::SetReGenreDecision {
                                        proposal_id: pid,
                                        decision: ReGenreDecision::Overridden(rg.clone()),
                                    });
                                    if record_last_approved_genre(config, rg) {
                                        outcome.config_changed = true;
                                    }
                                    if let Some(tid) = filtered_proposals
                                        .iter()
                                        .find(|p| p.id == pid)
                                        .map(|p| p.track_id)
                                    {
                                        acted_track_ids.push(tid);
                                    }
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
                                if let Some(tid) = filtered_proposals
                                    .iter()
                                    .find(|p| p.id == pid)
                                    .map(|p| p.track_id)
                                {
                                    acted_track_ids.push(tid);
                                }
                            }
                            close_menu = true;
                        }

                        ui.separator();
                    } else {
                        let in_place_mode = config.is_in_place_mode();
                        let can_assign_now =
                            !is_analyzing_audio && (in_place_mode || config.output_dir.is_some());
                        if ui
                            .add_enabled(
                                can_assign_now,
                                egui::Button::new("Assign Genre... (O / G)").frame(false),
                            )
                            .clicked()
                        {
                            state.override_genre_input = menu.primary_proposed_genre.clone();
                            state.override_target_proposal_ids.clear();
                            state.override_target_track_ids = menu.target_track_ids.clone();
                            state.override_just_opened = true;
                            close_menu = true;
                        }

                        if let Some(last_genre) = config.last_approved_regene_genre.clone() {
                            if ui
                                .add_enabled(
                                    can_assign_now,
                                    egui::Button::new(format!(
                                        "Use Last Approved -> {last_genre}"
                                    ))
                                    .frame(false),
                                )
                                .clicked()
                            {
                                let tids = menu.target_track_ids.clone();
                                config.record_recent_genre(&last_genre);
                                outcome.config_changed = true;
                                acted_track_ids.extend(&tids);
                                if audio
                                    .current_track_id()
                                    .is_some_and(|cid| tids.contains(&cid))
                                {
                                    audio.stop();
                                }
                                engine.send(EngineCommand::InstantReGenreAssign {
                                    track_ids: tids.clone(),
                                    new_genre: last_genre,
                                });
                                for tid in &tids {
                                    state.selection.checked_ids.remove(tid);
                                }
                                close_menu = true;
                            }
                        }

                        if model_installed
                            && ui
                                .add_enabled(
                                    !is_busy,
                                    egui::Button::new("Analyze Audio in Re-genre Lab").frame(false),
                                )
                                .clicked()
                        {
                            engine.send(EngineCommand::RunReGenreAnalysis {
                                scope: ReGenreScope::TrackIds(menu.target_track_ids.clone()),
                                min_confidence: state.min_confidence,
                                force_reanalyze: true,
                            });
                            close_menu = true;
                        }

                        ui.separator();
                    }

                    // --- Section 2: Playlists ---
                    if ui
                        .selectable_label(
                            false,
                            format!("Add to Current Set ({active_playlist_name}) (P)"),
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
                            format!("{picker_arrow} Add to Any Playlist..."),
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
                    if ui.selectable_label(false, "Edit All Tags... (E)").clicked() {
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
                    if ui.selectable_label(false, ai_lbl).clicked() {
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

                    // --- Section 4: Utility Buckets & Recycle Bin ---
                    let loops_lbl = if config.is_in_place_mode() {
                        "Tag as LOOPS"
                    } else {
                        "Move to LOOPS"
                    };
                    if (config.is_in_place_mode() || config.output_dir.is_some())
                        && ui
                            .selectable_label(false, loops_lbl)
                            .on_hover_text(if config.is_in_place_mode() {
                                "Write LOOPS genre tag to selected track(s)"
                            } else {
                                "Move selected track(s) to <Output>\\LOOPS\\"
                            })
                            .clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if menu.target_track_ids.contains(&playing_id) {
                                if config.regene_auto_advance_play {
                                    acted_track_ids = menu.target_track_ids.clone();
                                } else {
                                    audio.stop();
                                }
                            }
                        }
                        engine.send(EngineCommand::MoveTracksToLoops {
                            track_ids: menu.target_track_ids.clone(),
                        });
                        for id in &menu.target_track_ids {
                            state.selection.checked_ids.remove(id);
                        }
                        close_menu = true;
                    }
                    if ui
                        .selectable_label(false, "Move to Recycle Bin (Delete)")
                        .clicked()
                    {
                        delete_regene_tracks(
                            &menu.target_track_ids,
                            filtered_proposals,
                            visible_track_ids,
                            state,
                            config,
                            audio,
                            engine,
                        );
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
    acted_track_ids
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
                ("Shift+0 .. 9", "Jump to 0% .. 90% of current track"),
                ("1 .. 6", "Switch main tabs (Home, LIBRARY, SONIC, ZIPCLEAN, RE-GENRE, DETECT AI)"),
                ("M", "Mute / Unmute preview audio"),
                ("X", "Tick / untick checkboxes for highlighted rows"),
                ("P", "Add checked / highlighted / playing track(s) to current Set"),
                ("Y", "Approve proposed genre on playing track (or selected if none playing)"),
                ("O / G", "Override / assign Genre on playing track (or selected if none playing)"),
                ("K", "Keep original genre on playing track (or selected if none playing)"),
                ("E", "Edit embedded tags in place (Genre, Artist, Title, Album, BPM, Key, Comment)"),
                ("Delete", "Move selected / focused tracks to Recycle Bin"),
                ("F3 / Ctrl+F or /", "Focus search box & replace existing text"),
                ("Ctrl+Z / Ctrl+Y", "Undo / Redo last action (also Ctrl+Shift+Z)"),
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
            has_proposal: true,
            file_path: format!("C:\\music\\track_{id}.mp3"),
            file_name: format!("track_{id}.mp3"),
            extension: "mp3".to_string(),
            artist: Some(artist.to_string()),
            title: Some(title.to_string()),
            album: None,
            bpm: Some(128.0),
            duration_secs: Some(240.0),
            comment: None,
            musical_key: None,
            file_size: 10_000,
            genre_source: "tag".to_string(),
            status: muz_core::TrackStatus::Sorted,
            processed_at: "2026-12-07T00:00:00Z".to_string(),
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

    #[test]
    fn record_last_approved_genre_trims_and_deduplicates() {
        let mut cfg = AppConfig::default();
        assert!(!record_last_approved_genre(&mut cfg, "   "));
        assert!(cfg.last_approved_regene_genre.is_none());

        assert!(record_last_approved_genre(&mut cfg, "  Tech House  "));
        assert_eq!(
            cfg.last_approved_regene_genre.as_deref(),
            Some("Tech House")
        );
        assert!(!record_last_approved_genre(&mut cfg, "Tech House"));
        assert!(record_last_approved_genre(&mut cfg, "Minimal"));
        assert_eq!(cfg.last_approved_regene_genre.as_deref(), Some("Minimal"));
    }

    #[test]
    fn regene_sorting_and_targets_handle_unanalyzed_all_library_rows() {
        let mut analyzed = stub_row(
            10,
            "Beta",
            "Analyzed",
            "House",
            "Tech House",
            0.75,
            ReGenreDecision::Pending,
        );
        analyzed.track_id = 501;

        let mut unanalyzed_z = stub_row(
            0,
            "Zed",
            "Zebra",
            "Techno",
            "",
            -1.0,
            ReGenreDecision::Pending,
        );
        unanalyzed_z.track_id = 502;
        unanalyzed_z.has_proposal = false;

        let mut unanalyzed_a = stub_row(
            0,
            "Alpha",
            "Acorn",
            "Ambient",
            "",
            -1.0,
            ReGenreDecision::Pending,
        );
        unanalyzed_a.track_id = 503;
        unanalyzed_a.has_proposal = false;

        let mut rows = [&unanalyzed_z, &analyzed, &unanalyzed_a];
        for col in [
            ReGenreSortColumn::ProposedGenre,
            ReGenreSortColumn::Confidence,
            ReGenreSortColumn::Decision,
        ] {
            for asc in [true, false] {
                rows.sort_by(|x, y| compare_regene_proposals(x, y, col, asc));
                assert_eq!(rows[0].track_id, 501);
                assert_eq!(rows[1].track_id, 503);
                assert_eq!(rows[2].track_id, 502);
            }
        }

        let visible_ids = vec![501, 502, 503];
        let mut sel = MultiSelectState::default();
        sel.checked_ids.insert(502);
        sel.handle_row_click(&visible_ids, 502, false, false);

        // Playing/selected unanalyzed row is excluded from proposal decisions
        let dec_targets =
            resolve_decision_target_proposals(&rows, &visible_ids, &sel, Some(502));
        assert!(dec_targets.is_empty());

        // But included in Quick-Assign / instant genre assignment targets
        let any_targets = resolve_any_target_proposals(&rows, &visible_ids, &sel, Some(502));
        assert_eq!(
            any_targets.iter().map(|r| r.track_id).collect::<Vec<_>>(),
            vec![502]
        );
    }

    #[test]
    fn regene_sorting_supports_all_library_metadata_columns() {
        let mut r1 = stub_row(1, "A", "A", "House", "House", 0.5, ReGenreDecision::Pending);
        r1.bpm = Some(132.0);
        r1.musical_key = Some("8A".to_string());
        r1.duration_secs = Some(240.0);
        r1.extension = "wav".to_string();
        r1.album = Some("Zebra LP".to_string());
        r1.file_size = 20_000;
        r1.processed_at = "2026-01-01T00:00:00Z".to_string();

        let mut r2 = stub_row(2, "B", "B", "Techno", "Techno", 0.6, ReGenreDecision::Pending);
        r2.bpm = Some(124.0);
        r2.musical_key = Some("11B".to_string());
        r2.duration_secs = Some(180.0);
        r2.extension = "mp3".to_string();
        r2.album = Some("Alpha EP".to_string());
        r2.file_size = 5_000;
        r2.processed_at = "2026-06-01T00:00:00Z".to_string();

        let mut r3 = stub_row(3, "C", "C", "Dub", "Dub", 0.7, ReGenreDecision::Pending);
        r3.bpm = None;
        r3.musical_key = None;
        r3.duration_secs = None;
        r3.extension = "flac".to_string();
        r3.album = None;
        r3.file_size = 50_000;
        r3.processed_at = "2026-03-01T00:00:00Z".to_string();

        let mut rows = [&r1, &r3, &r2];
        rows.sort_by(|x, y| {
            compare_regene_proposals(x, y, ReGenreSortColumn::Meta(TrackMetaColumn::Bpm), true)
        });
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 1, 3]);

        rows.sort_by(|x, y| {
            compare_regene_proposals(x, y, ReGenreSortColumn::Meta(TrackMetaColumn::Album), true)
        });
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 1, 3]);

        rows.sort_by(|x, y| {
            compare_regene_proposals(x, y, ReGenreSortColumn::Meta(TrackMetaColumn::Size), false)
        });
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![3, 1, 2]);
    }
}
