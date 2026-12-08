use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use egui::{RichText, ScrollArea, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    resolve_existing_genre_dir, AiVerdict, AppConfig, EngineCommand, EngineHandle, GenreCount,
    GenreEngine, LibraryColumn, TagEditPatch, TagFieldEdit, TrackFilter, TrackRecord, TrackStatus,
};

use crate::audio::{
    next_track_index_after_delete, render_inline_scrubber, shift_digit_seek_fraction, AudioPlayer,
    PlaybackQueueItem, PlaybackSource,
};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_pink, accent_purple, accent_red,
    adaptive_table_prepare, adaptive_table_record_widths, bg_elevated, bg_surface, border_subtle,
    compact_icon_toggle_button, format_bytes, full_width_card, list_header_height,
    list_row_height, list_text_secondary_size, list_text_size, prominent_search_bar,
    responsive_split_bar, status_pill, styled_tab_button, text_muted, text_on_accent,
    text_primary, toolbar_wrapped, TableColumnSpec,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::genre_ui::genre_color;
use crate::views::playlist::start_track_drag;
use crate::views::selection::MultiSelectState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Genre,
    Bpm,
    Key,
    Duration,
    Format,
    Album,
    Comment,
    Folder,
    Source,
    Size,
    DateAdded,
    Status,
}

fn sort_column_for_library_column(col: LibraryColumn) -> Option<SortColumn> {
    match col {
        LibraryColumn::Genre => Some(SortColumn::Genre),
        LibraryColumn::Bpm => Some(SortColumn::Bpm),
        LibraryColumn::Key => Some(SortColumn::Key),
        LibraryColumn::Duration => Some(SortColumn::Duration),
        LibraryColumn::Format => Some(SortColumn::Format),
        LibraryColumn::Album => Some(SortColumn::Album),
        LibraryColumn::Comment => Some(SortColumn::Comment),
        LibraryColumn::Folder => Some(SortColumn::Folder),
        LibraryColumn::Source => Some(SortColumn::Source),
        LibraryColumn::Size => Some(SortColumn::Size),
        LibraryColumn::DateAdded => Some(SortColumn::DateAdded),
        LibraryColumn::Status => Some(SortColumn::Status),
        LibraryColumn::Actions => None,
    }
}

fn library_column_for_sort_column(col: SortColumn) -> Option<LibraryColumn> {
    match col {
        SortColumn::Name => None,
        SortColumn::Genre => Some(LibraryColumn::Genre),
        SortColumn::Bpm => Some(LibraryColumn::Bpm),
        SortColumn::Key => Some(LibraryColumn::Key),
        SortColumn::Duration => Some(LibraryColumn::Duration),
        SortColumn::Format => Some(LibraryColumn::Format),
        SortColumn::Album => Some(LibraryColumn::Album),
        SortColumn::Comment => Some(LibraryColumn::Comment),
        SortColumn::Folder => Some(LibraryColumn::Folder),
        SortColumn::Source => Some(LibraryColumn::Source),
        SortColumn::Size => Some(LibraryColumn::Size),
        SortColumn::DateAdded => Some(LibraryColumn::DateAdded),
        SortColumn::Status => Some(LibraryColumn::Status),
    }
}

#[derive(Default)]
pub struct TagEditorState {
    pub target_ids: Vec<i64>,
    pub is_bulk: bool,
    pub header_label: String,
    pub format_summary: String,
    pub sample_path: String,
    pub just_opened: bool,
    pub genre: String,
    pub apply_genre: bool,
    pub artist: String,
    pub apply_artist: bool,
    pub title: String,
    pub apply_title: bool,
    pub album: String,
    pub apply_album: bool,
    pub bpm: String,
    pub apply_bpm: bool,
    pub musical_key: String,
    pub apply_musical_key: bool,
    pub comment: String,
    pub apply_comment: bool,
}

#[derive(Default)]
pub struct LibraryRenderOutcome {
    pub query_changed: bool,
    pub config_changed: bool,
    pub add_to_playlist_ids: Vec<i64>,
    pub toggle_playlist_panel: bool,
    pub analyze_genre_track_ids: Vec<i64>,
    pub analyze_ai_track_ids: Vec<i64>,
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
    pub pending_autoplay_focus_id: Option<i64>,
    pub focus_search_requested: bool,
    pub show_shortcuts_help: bool,
    pub more_genres_open: bool,
    pub more_genres_search: String,
    pub context_menu: Option<TrackContextMenu>,
    pub confirm_permanent_ids: Option<Vec<i64>>,
    pub assign_target_track_ids: Vec<i64>,
    pub assign_genre_input: String,
    pub assign_just_opened: bool,
    pub tag_editor: Option<TagEditorState>,
}

#[allow(clippy::too_many_arguments)]
fn delete_library_tracks(
    targets: &[i64],
    permanent: bool,
    sorted_tracks: &[&TrackRecord],
    sorted_ids: &[i64],
    state: &mut LibraryViewState,
    config: &AppConfig,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) {
    if targets.is_empty() {
        return;
    }
    if config.auto_play_next_on_delete {
        if let Some(next_idx) = next_track_index_after_delete(sorted_ids, targets) {
            if let Some(next_track) = sorted_tracks.get(next_idx) {
                state
                    .selection
                    .handle_row_click(sorted_ids, next_track.id, false, false);
                state.pending_scroll_row = Some(next_idx);
                audio.play_track(
                    next_track.id,
                    Path::new(&next_track.file_path),
                    next_track.duration_secs,
                    config.needle_drop_preview,
                );
                let q = sorted_tracks
                    .iter()
                    .filter(|t| !targets.contains(&t.id))
                    .map(|t| {
                        PlaybackQueueItem::new(
                            t.id,
                            std::path::PathBuf::from(&t.file_path),
                            t.duration_secs,
                        )
                    })
                    .collect();
                audio.set_playback_queue(PlaybackSource::Library, q);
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
pub fn render_library(
    ui: &mut Ui,
    config: &mut AppConfig,
    tracks: &[TrackRecord],
    library_genres: &[GenreCount],
    ai_badges: &HashMap<i64, (AiVerdict, f32)>,
    is_rescanning_db: bool,
    active_playlist_name: &str,
    playlist_panel_visible: bool,
    state: &mut LibraryViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> LibraryRenderOutcome {
    let mut outcome = LibraryRenderOutcome::default();
    let in_place = config.is_in_place_mode();

    full_width_card(ui, |ui| {
        let shown_count = tracks.len();
        let mut rescan_clicked = false;
        let mut toggle_set_clicked = false;

        responsive_split_bar(
            ui,
            "library_filter_bar",
            860.0,
            |ui| {
                let filters: &[(&str, TrackFilter)] = if in_place {
                    &[
                        ("All", TrackFilter::All),
                        ("Tagged", TrackFilter::Sorted),
                        ("Untagged", TrackFilter::Unknown),
                    ]
                } else {
                    &[
                        ("All", TrackFilter::All),
                        ("Sorted", TrackFilter::Sorted),
                        ("UNKNOWN", TrackFilter::Unknown),
                        ("DUPES", TrackFilter::Dupe),
                    ]
                };
                for &(label, f) in filters {
                    if styled_tab_button(ui, state.filter == f, label, text_primary()).clicked() {
                        state.filter = f;
                        outcome.query_changed = true;
                    }
                }

                ui.separator();

                if prominent_search_bar(
                    ui,
                    "library_search",
                    &mut state.search,
                    "Search tracks, artist, title, genre… (F3)",
                    &mut state.focus_search_requested,
                    240.0,
                    380.0,
                )
                .changed
                {
                    outcome.query_changed = true;
                }
            },
            |ui| {
                ui.label(
                    RichText::new(format!("Showing {shown_count} track(s)"))
                        .size(12.0)
                        .color(text_muted()),
                );
                ui.add_enabled_ui(!is_rescanning_db, |ui| {
                    if compact_icon_toggle_button(ui, false, "↻", accent_cyan())
                        .on_hover_text(if is_rescanning_db {
                            "Rescanning database…"
                        } else {
                            "Rescan DB: verify database track references on disk, remove missing files, and index any new files in the output folder"
                        })
                        .clicked()
                    {
                        rescan_clicked = true;
                    }
                });
                if compact_icon_toggle_button(ui, playlist_panel_visible, "🎧", accent_cyan())
                    .on_hover_text(if playlist_panel_visible {
                        "Hide Set Builder"
                    } else {
                        "Open Set Builder"
                    })
                    .clicked()
                {
                    toggle_set_clicked = true;
                }
            },
        );

        if rescan_clicked {
            engine.send(EngineCommand::RescanDatabase);
        }
        if toggle_set_clicked {
            outcome.toggle_playlist_panel = true;
        }

        // Quick Multi-Select Genre Filter Bar (colored text by default; filled pill when toggled on)
        let quick_pills = build_quick_genre_pills(config, library_genres, 8);
        if !quick_pills.is_empty() || !state.genre_filters.is_empty() {
            ui.add_space(5.0);
            toolbar_wrapped(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                ui.label(
                    RichText::new("Genres:")
                        .size(11.5)
                        .color(text_muted()),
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
                                .color(text_on_accent()),
                        )
                        .fill(col)
                        .stroke(egui::Stroke::new(1.0_f32, col))
                        .rounding(egui::Rounding::same(12.0))
                        .wrap_mode(egui::TextWrapMode::Extend)
                    } else {
                        egui::Button::new(RichText::new(&label).size(11.5).color(col))
                            .fill(egui::Color32::TRANSPARENT)
                            .stroke(egui::Stroke::NONE)
                            .rounding(egui::Rounding::same(12.0))
                            .wrap_mode(egui::TextWrapMode::Extend)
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
                        if !in_place {
                            if let Some(ref out) = config.output_dir {
                                let folder = resolve_existing_genre_dir(out, pill_genre);
                                if ui.button("📁 Open Genre Folder").clicked() {
                                    open_in_explorer(&folder);
                                    ui.close_menu();
                                }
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
                                    .color(text_on_accent()),
                            )
                            .fill(col)
                            .rounding(egui::Rounding::same(12.0))
                            .wrap_mode(egui::TextWrapMode::Extend),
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
                                .color(text_on_accent()),
                        )
                        .fill(accent_amber())
                        .rounding(egui::Rounding::same(10.0))
                        .wrap_mode(egui::TextWrapMode::Extend)
                    } else {
                        egui::Button::new(
                            RichText::new("Exclude").size(11.5).color(text_muted()),
                        )
                        .fill(bg_elevated())
                        .rounding(egui::Rounding::same(10.0))
                        .wrap_mode(egui::TextWrapMode::Extend)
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
                        .small_button(RichText::new("✕ Clear Filters").color(accent_red()))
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
        full_width_card(ui, |ui| {
            ui.label(RichText::new("No tracks match the current filter.").color(text_muted()));
        });
        render_more_genres_window(ui.ctx(), config, library_genres, state, &mut outcome);
        return outcome;
    }

    let visible_cols = config.visible_library_columns();
    if let Some(sort_col) = state.sort_col {
        if let Some(lcol) = library_column_for_sort_column(sort_col) {
            if !visible_cols.contains(&lcol) {
                state.sort_col = None;
            }
        }
    }

    let mut sorted_tracks: Vec<&TrackRecord> = tracks.iter().collect();
    if let Some(col) = state.sort_col {
        let asc = state.sort_asc;
        sorted_tracks.sort_by(|a, b| compare_tracks(a, b, col, asc));
    }

    let sorted_ids: Vec<i64> = sorted_tracks.iter().map(|t| t.id).collect();
    state.selection.retain_visible(&sorted_ids);
    if let Some(aid) = state.pending_autoplay_focus_id.take() {
        if let Some(idx) = sorted_ids.iter().position(|&id| id == aid) {
            state.selection.handle_row_click(&sorted_ids, aid, false, false);
            state.pending_scroll_row = Some(idx);
        }
    }
    let prev_playing_id = audio.current_track_id();

    // DJ Keyboard Controls (active when no text box, modal, or context menu has focus)
    let modal_open = state.confirm_permanent_ids.is_some()
        || !state.assign_target_track_ids.is_empty()
        || state.tag_editor.is_some()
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

        // 4. Seek & Transport: Left/A (-10s / -30s), Right/D (+10s / +30s), Shift+0-9 needle drop, M mute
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
        if ui.input(|i| i.key_pressed(egui::Key::E)) {
            let targets = selected_or_focused_in_order(&sorted_ids, &state.selection);
            if !targets.is_empty() {
                open_tag_editor(&mut state.tag_editor, tracks, &targets);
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
            delete_library_tracks(
                &targets,
                false,
                &sorted_tracks,
                &sorted_ids,
                state,
                config,
                audio,
                engine,
            );
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.selection.clear_highlight();
        }
        if ui.input(|i| i.key_pressed(egui::Key::P)) {
            let targets = selected_or_focused_in_order(&sorted_ids, &state.selection);
            if !targets.is_empty() {
                outcome.add_to_playlist_ids = targets;
            }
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

    full_width_card(ui, |ui| {
        let mut open_assign = false;
        let mut open_edit_tags = false;
        let mut add_to_set = false;
        let mut delete_recycle = false;
        let mut confirm_permanent = false;
        let selected_count = selected_vec.len();

        responsive_split_bar(
            ui,
            "library_batch_bar",
            980.0,
            |ui| {
                if ui.button("Select All").clicked() {
                    state.selection.select_all_checked(&sorted_ids);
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
                    .color(accent_cyan()),
                );
                if !state.selection.highlighted_ids.is_empty() {
                    status_pill(
                        ui,
                        &format!("{} highlighted", state.selection.highlighted_ids.len()),
                        text_muted(),
                    );
                }

                ui.separator();

                if ui
                    .checkbox(&mut config.auto_play_on_nav, "Auto-play Up/Dn/WS")
                    .on_hover_text("Automatically start playing when stepping rows with Up/Down or W/S")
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
                    .checkbox(
                        &mut config.needle_drop_preview,
                        format!("Needle-drop {nd_pct}%"),
                    )
                    .on_hover_text(format!(
                        "Jump {nd_pct}% into tracks (>20s) on keyboard playback to preview drops faster"
                    ))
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
            },
            |ui| {
                ui.add_enabled_ui(any_selected, |ui| {
                    let assign_lbl = if in_place { "Tag Genre…" } else { "Assign Genre…" };
                    let assign_tip = if in_place {
                        "Write Genre tag into selected tracks in place (0 files moved) (G)"
                    } else {
                        "Move all selected tracks into a genre folder & update Genre tag (G)"
                    };
                    if ui
                        .button(
                            RichText::new(assign_lbl)
                                .strong()
                                .color(accent_cyan()),
                        )
                        .on_hover_text(assign_tip)
                        .clicked()
                    {
                        open_assign = true;
                    }

                    if ui
                        .button(
                            RichText::new("🏷 Edit Tags…")
                                .strong()
                                .color(accent_emerald()),
                        )
                        .on_hover_text("Edit Genre, Artist, Title, Album, BPM, Key & Comment in place (E)")
                        .clicked()
                    {
                        open_edit_tags = true;
                    }

                    if ui
                        .button(
                            RichText::new("+ Add to Set")
                                .strong()
                                .color(accent_emerald()),
                        )
                        .on_hover_text(format!(
                            "Add checked tracks (in current order) to set \"{active_playlist_name}\" (P)"
                        ))
                        .clicked()
                    {
                        add_to_set = true;
                    }

                    if ui
                        .button(
                            RichText::new("Move Selected to Recycle Bin")
                                .strong()
                                .color(accent_amber()),
                        )
                        .clicked()
                    {
                        delete_recycle = true;
                    }

                    if ui
                        .button(RichText::new("Delete Permanently…").color(accent_red()))
                        .clicked()
                    {
                        confirm_permanent = true;
                    }
                });
            },
        );

        if open_assign {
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
        if open_edit_tags {
            open_tag_editor(&mut state.tag_editor, tracks, &selected_vec);
        }
        if add_to_set {
            outcome.add_to_playlist_ids = sorted_ids
                .iter()
                .copied()
                .filter(|id| state.selection.is_checked(*id))
                .collect();
        }
        if delete_recycle {
            delete_library_tracks(
                &selected_vec,
                false,
                &sorted_tracks,
                &sorted_ids,
                state,
                config,
                audio,
                engine,
            );
            state.selection.clear_checked();
        }
        if confirm_permanent {
            state.confirm_permanent_ids = Some(selected_vec.clone());
        }
    });

    ui.add_space(6.0);

    let all_selected =
        !sorted_ids.is_empty() && sorted_ids.iter().all(|id| state.selection.is_checked(*id));
    let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
    let pointer_pos = ui.ctx().pointer_interact_pos().unwrap_or(egui::Pos2::ZERO);

    let col_mask: u32 = visible_cols.iter().fold(0u32, |acc, c| acc | c.bit());

    full_width_card(ui, |ui| {
        let table_avail_w = ui.available_width();
        let mut col_specs = Vec::with_capacity(2 + visible_cols.len());
        col_specs.push(TableColumnSpec {
            fixed: true,
            default_w: 28.0,
            min_w: 28.0,
            flex: 0.0,
        });
        col_specs.push(TableColumnSpec {
            fixed: false,
            default_w: 340.0,
            min_w: 210.0,
            flex: 4.0,
        });
        for &col in &visible_cols {
            let (default_w, min_w, flex) = match col {
                LibraryColumn::Genre => (118.0, 78.0, 1.0),
                LibraryColumn::Bpm => (64.0, 50.0, 0.35),
                LibraryColumn::Key => (64.0, 48.0, 0.35),
                LibraryColumn::Duration => (68.0, 54.0, 0.35),
                LibraryColumn::Format => (60.0, 48.0, 0.30),
                LibraryColumn::Album => (135.0, 80.0, 1.2),
                LibraryColumn::Comment => (160.0, 85.0, 1.4),
                LibraryColumn::Folder => (140.0, 85.0, 1.2),
                LibraryColumn::Source => (92.0, 68.0, 0.6),
                LibraryColumn::Size => (74.0, 56.0, 0.4),
                LibraryColumn::DateAdded => (94.0, 76.0, 0.5),
                LibraryColumn::Status => (138.0, 86.0, 0.9),
                LibraryColumn::Actions => (178.0, 152.0, 0.5),
            };
            col_specs.push(TableColumnSpec {
                fixed: false,
                default_w,
                min_w,
                flex,
            });
        }
        let sig = col_mask as u64;
        let (fitted, reset_cols) =
            adaptive_table_prepare(ui, "library_adaptive_cols", sig, &col_specs, table_avail_w);
        let mut actual_widths: Vec<f32> = Vec::new();

        ScrollArea::horizontal()
            .id_salt("library_table_hscroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.push_id(("library_table_cols", col_mask), |ui| {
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
            let row_h = list_row_height(28.0);
            table
                .header(header_h, |mut header| {
                    header.col(|ui| {
                        let mut hdr_checked = all_selected;
                        let resp = ui.checkbox(&mut hdr_checked, "");
                        if resp.changed() {
                            if hdr_checked {
                                state.selection.select_all_checked(&sorted_ids);
                            } else {
                                state.selection.clear_checked();
                            }
                        }
                        resp.context_menu(|ui| {
                            render_column_header_menu(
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
                        render_header_cell(
                            ui,
                            config,
                            state,
                            &mut outcome,
                            None,
                            Some(SortColumn::Name),
                            "Track / Filename (click to play / stop)",
                        );
                    });
                    for &col in &visible_cols {
                        header.col(|ui| {
                            render_header_cell(
                                ui,
                                config,
                                state,
                                &mut outcome,
                                Some(col),
                                sort_column_for_library_column(col),
                                col.label(),
                            );
                        });
                    }
                })
                .body(|body| {
                    actual_widths = body.widths().to_vec();
                    body.rows(row_h, sorted_tracks.len(), |mut row| {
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
                                            "Click to stop • Drag to Set Builder • Shift/Ctrl+click to select • Right-click for menu • {}",
                                            t.file_path
                                        )
                                    } else {
                                        format!(
                                            "Click to play • Drag to Set Builder • Shift/Ctrl+click to select • Right-click for menu • {}",
                                            t.file_path
                                        )
                                    });

                                if resp.drag_started() {
                                    let drag_ids = if state.selection.is_checked(t.id)
                                        && state.selection.checked_ids.len() > 1
                                    {
                                        sorted_ids
                                            .iter()
                                            .copied()
                                            .filter(|id| state.selection.is_checked(*id))
                                            .collect()
                                    } else if state.selection.is_highlighted(t.id)
                                        && state.selection.highlighted_ids.len() > 1
                                    {
                                        sorted_ids
                                            .iter()
                                            .copied()
                                            .filter(|id| state.selection.is_highlighted(*id))
                                            .collect()
                                    } else {
                                        vec![t.id]
                                    };
                                    start_track_drag(ui.ctx(), drag_ids, &label);
                                }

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

                                if is_playing_row
                                    && render_inline_scrubber(ui, ("lib_scrub", t.id), 180.0, audio)
                                {
                                    row_click_handled = true;
                                }
                            });
                        });

                        for &col in &visible_cols {
                            match col {
                                LibraryColumn::Genre => {
                                    row.col(|ui| {
                                        let gcol = genre_color(&t.genre);
                                        ui.label(
                                            RichText::new(&t.genre)
                                                .size(row_font)
                                                .strong()
                                                .color(gcol),
                                        );
                                    });
                                }
                                LibraryColumn::Bpm => {
                                    row.col(|ui| {
                                        let txt = format_bpm(t.bpm);
                                        let color = if t.bpm.is_some() {
                                            text_primary()
                                        } else {
                                            text_muted()
                                        };
                                        ui.label(
                                            RichText::new(txt)
                                                .size(row_font)
                                                .monospace()
                                                .color(color),
                                        );
                                    });
                                }
                                LibraryColumn::Key => {
                                    row.col(|ui| {
                                        let key_text = t
                                            .musical_key
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty());
                                        let (label, color) = match key_text {
                                            Some(k) => (k, accent_cyan()),
                                            None => ("-", text_muted()),
                                        };
                                        ui.label(
                                            RichText::new(label)
                                                .monospace()
                                                .size(sub_font)
                                                .color(color),
                                        );
                                    });
                                }
                                LibraryColumn::Duration => {
                                    row.col(|ui| {
                                        let txt = format_duration_col(t.duration_secs);
                                        let color = if t.duration_secs.is_some() {
                                            text_primary()
                                        } else {
                                            text_muted()
                                        };
                                        ui.label(
                                            RichText::new(txt)
                                                .size(row_font)
                                                .monospace()
                                                .color(color),
                                        );
                                    });
                                }
                                LibraryColumn::Format => {
                                    row.col(|ui| {
                                        let ext_upper = t.extension.to_uppercase();
                                        let is_lossless = matches!(
                                            t.extension.to_ascii_lowercase().as_str(),
                                            "wav" | "flac" | "aiff" | "aif"
                                        );
                                        let color = if is_lossless {
                                            accent_cyan()
                                        } else {
                                            text_muted()
                                        };
                                        ui.label(
                                            RichText::new(ext_upper)
                                                .monospace()
                                                .size(sub_font)
                                                .color(color),
                                        );
                                    });
                                }
                                LibraryColumn::Album => {
                                    row.col(|ui| {
                                        let album_text = t
                                            .album
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty());
                                        let (label, color) = match album_text {
                                            Some(a) => (a, text_primary()),
                                            None => ("-", text_muted()),
                                        };
                                        ui.label(
                                            RichText::new(label).size(sub_font).color(color),
                                        );
                                    });
                                }
                                LibraryColumn::Comment => {
                                    row.col(|ui| {
                                        let cmt = t
                                            .comment
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty());
                                        let (label, color) = match cmt {
                                            Some(c) => (c, text_primary()),
                                            None => ("-", text_muted()),
                                        };
                                        ui.label(
                                            RichText::new(label).size(sub_font).color(color),
                                        )
                                        .on_hover_text(cmt.unwrap_or(""));
                                    });
                                }
                                LibraryColumn::Folder => {
                                    row.col(|ui| {
                                        let folder_name = track_folder_name(t);
                                        let color = if folder_name == "-" {
                                            text_muted()
                                        } else {
                                            text_primary()
                                        };
                                        ui.label(
                                            RichText::new(folder_name).size(sub_font).color(color),
                                        )
                                        .on_hover_text(&t.file_path);
                                    });
                                }
                                LibraryColumn::Source => {
                                    row.col(|ui| {
                                        ui.label(
                                            RichText::new(&t.genre_source)
                                                .size(sub_font)
                                                .color(text_muted()),
                                        );
                                    });
                                }
                                LibraryColumn::Size => {
                                    row.col(|ui| {
                                        ui.label(
                                            RichText::new(format_bytes(t.file_size))
                                                .size(row_font),
                                        );
                                    });
                                }
                                LibraryColumn::DateAdded => {
                                    row.col(|ui| {
                                        ui.label(
                                            RichText::new(format_date_added(&t.processed_at))
                                                .monospace()
                                                .size(sub_font)
                                                .color(text_muted()),
                                        )
                                        .on_hover_text(&t.processed_at);
                                    });
                                }
                                LibraryColumn::Status => {
                                    row.col(|ui| {
                                        let (lbl, col) = match t.status {
                                            TrackStatus::Sorted => (
                                                if in_place { "Tagged" } else { "Sorted" },
                                                accent_emerald(),
                                            ),
                                            TrackStatus::Unknown => (
                                                if in_place { "Untagged" } else { "UNKNOWN" },
                                                accent_amber(),
                                            ),
                                            TrackStatus::Dupe => ("DUPES", accent_purple()),
                                        };
                                        status_pill(ui, lbl, col);
                                        if let Some(&(verdict, prob)) = ai_badges.get(&t.id) {
                                            let (ai_lbl, ai_col) = match verdict {
                                                AiVerdict::LikelyAi => {
                                                    (format!("AI {:.0}%", prob * 100.0), accent_red())
                                                }
                                                AiVerdict::Uncertain => (
                                                    format!("AI? {:.0}%", prob * 100.0),
                                                    accent_amber(),
                                                ),
                                                AiVerdict::LikelyHuman => {
                                                    ("Human".to_string(), text_muted())
                                                }
                                            };
                                            ui.add_space(4.0);
                                            status_pill(ui, &ai_lbl, ai_col);
                                        }
                                    });
                                }
                                LibraryColumn::Actions => {
                                    row.col(|ui| {
                                        if t.status != TrackStatus::Dupe {
                                            let btn_lbl = if in_place {
                                                "Tag Genre"
                                            } else {
                                                "Assign Genre"
                                            };
                                            if ui.small_button(btn_lbl).clicked() {
                                                state.assign_target_track_ids = vec![t.id];
                                                state.assign_just_opened = true;
                                                state.assign_genre_input = if t.genre == "UNKNOWN" {
                                                    String::new()
                                                } else {
                                                    t.genre.clone()
                                                };
                                                row_click_handled = true;
                                            }
                                        }
                                        if ui
                                            .small_button("Tags")
                                            .on_hover_text("Edit embedded audio tags in place (E)")
                                            .clicked()
                                        {
                                            open_tag_editor(&mut state.tag_editor, tracks, &[t.id]);
                                            row_click_handled = true;
                                        }
                                        if let Some(parent) = Path::new(&t.file_path).parent() {
                                            if ui
                                                .small_button("📁")
                                                .on_hover_text("Open folder")
                                                .clicked()
                                            {
                                                open_in_explorer(parent);
                                                row_click_handled = true;
                                            }
                                        }
                                    });
                                }
                            }
                        }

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
                                sorted_ids
                                    .iter()
                                    .copied()
                                    .filter(|id| state.selection.is_checked(*id))
                                    .collect()
                            } else if state.selection.is_highlighted(t.id)
                                && state.selection.highlighted_ids.len() > 1
                            {
                                sorted_ids
                                    .iter()
                                    .copied()
                                    .filter(|id| state.selection.is_highlighted(*id))
                                    .collect()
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
        });
        adaptive_table_record_widths(
            ui,
            "library_adaptive_cols",
            sig,
            &col_specs,
            &actual_widths,
            reset_cols,
        );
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
                    .color(accent_red()),
                );
                ui.label(
                    RichText::new("This removes the audio files from disk (bypassing the Recycle Bin) and cannot be undone.")
                        .color(text_muted()),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Yes, Delete Permanently").color(accent_red()))
                        .clicked()
                    {
                        delete_library_tracks(
                            &ids,
                            true,
                            &sorted_tracks,
                            &sorted_ids,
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

    // Inline modal to manually assign a genre (supports single or multiple selected tracks)
    if !state.assign_target_track_ids.is_empty() {
        let target_ids = state.assign_target_track_ids.clone();
        let target_count = target_ids.len();
        let move_btn_label = if in_place {
            if target_count == 1 {
                "Write Tag".to_string()
            } else {
                format!("Write Tag ({target_count} Tracks)")
            }
        } else if target_count == 1 {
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

        let win_title = if in_place {
            "Update Genre Tag In-Place"
        } else {
            "Assign Genre Folder"
        };

        egui::Window::new(win_title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.set_min_width(280.0);
                if in_place {
                    if target_count == 1 {
                        ui.label("Write Genre tag directly into the audio file (0 files moved):");
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "Write Genre tag directly into {target_count} selected tracks (0 files moved):"
                            ))
                            .strong()
                            .color(accent_emerald()),
                        );
                    }
                } else if target_count == 1 {
                    ui.label("Enter or pick a destination genre folder:");
                } else {
                    ui.label(
                        RichText::new(format!(
                            "Enter or pick a destination genre folder for {target_count} selected tracks:"
                        ))
                        .strong()
                        .color(accent_cyan()),
                    );
                }

                let mut input_out = egui::TextEdit::singleline(&mut state.assign_genre_input)
                    .hint_text("Type to search genres (e.g. Melodic Techno)…")
                    .desired_width(280.0)
                    .show(ui);
                if state.assign_just_opened {
                    let char_len = state.assign_genre_input.chars().count();
                    let range = egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(char_len),
                    );
                    input_out.state.cursor.set_char_range(Some(range));
                    input_out.state.store(ui.ctx(), input_out.response.id);
                    input_out.response.request_focus();
                    state.assign_just_opened = false;
                }
                let input_resp = input_out.response;

                let submitted_enter = input_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !state.assign_genre_input.trim().is_empty();

                // Live auto-populated genre suggestions dropdown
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
                                    "No known genre matches '{}' - will write custom genre tag",
                                    state.assign_genre_input.trim()
                                )
                            } else {
                                format!(
                                    "No known genre matches '{}' - will create new folder",
                                    state.assign_genre_input.trim()
                                )
                            };
                            ui.label(
                                RichText::new(hint_msg)
                                    .size(11.5)
                                    .color(accent_amber()),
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
                                let or_msg = if in_place {
                                    format!(
                                        "Or press {move_btn_label} to write custom genre '{}'",
                                        state.assign_genre_input.trim()
                                    )
                                } else {
                                    format!(
                                        "Or press {move_btn_label} to create new folder '{}'",
                                        state.assign_genre_input.trim()
                                    )
                                };
                                ui.label(
                                    RichText::new(or_msg)
                                        .size(11.0)
                                        .color(text_muted()),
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

    render_tag_editor_modal(
        ui.ctx(),
        config,
        library_genres,
        state,
        audio,
        engine,
        &mut outcome,
    );
    render_more_genres_window(ui.ctx(), config, library_genres, state, &mut outcome);
    render_shortcuts_window(ui.ctx(), state);
    render_track_context_menu(
        ui.ctx(),
        config,
        tracks,
        &sorted_tracks,
        &sorted_ids,
        library_genres,
        active_playlist_name,
        state,
        audio,
        engine,
        &mut outcome,
    );

    let now_playing = audio.current_track_id();
    if let Some(cid) = now_playing {
        if sorted_ids.contains(&cid)
            && (now_playing != prev_playing_id
                || audio.queue_source() == Some(PlaybackSource::Library))
        {
            let q = sorted_tracks
                .iter()
                .map(|t| {
                    PlaybackQueueItem::new(
                        t.id,
                        std::path::PathBuf::from(&t.file_path),
                        t.duration_secs,
                    )
                })
                .collect();
            audio.set_playback_queue(PlaybackSource::Library, q);
        }
    }

    outcome
}

fn selected_or_focused_in_order(sorted_ids: &[i64], selection: &MultiSelectState) -> Vec<i64> {
    if !selection.checked_ids.is_empty() {
        sorted_ids
            .iter()
            .copied()
            .filter(|id| selection.is_checked(*id))
            .collect()
    } else if !selection.highlighted_ids.is_empty() {
        sorted_ids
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

pub(crate) fn collect_all_genres(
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

pub(crate) fn filter_genres_by_query(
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
                ("Shift+0 .. 9", "Jump to 0% .. 90% of current track"),
                ("1 .. 6", "Switch main tabs (Home, LIBRARY, SONIC, ZIPCLEAN, RE-GENRE, DETECT AI)"),
                ("M", "Mute / Unmute preview audio"),
                ("X", "Tick / untick checkboxes for highlighted rows"),
                ("P", "Add checked / highlighted track(s) to current Set"),
                ("G", "Assign / update Genre on selected / focused tracks"),
                ("E", "Edit embedded tags in place (Genre, Artist, Title, Album, BPM, Key, Comment)"),
                ("Delete", "Move selected / focused tracks to Recycle Bin"),
                ("F3 / Ctrl+F or /", "Focus search box & replace existing text"),
                ("Ctrl+Z / Ctrl+Y", "Undo / Redo last action (also Ctrl+Shift+Z)"),
                ("Ctrl+A / Esc", "Tick all visible / Clear row highlight"),
                ("Right-Click row", "Live type-to-filter genre menu & actions"),
            ];
            egui::Grid::new("dj_shortcuts_grid")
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

#[allow(clippy::too_many_arguments)]
fn render_track_context_menu(
    ctx: &egui::Context,
    config: &mut AppConfig,
    tracks: &[TrackRecord],
    sorted_tracks: &[&TrackRecord],
    sorted_ids: &[i64],
    library_genres: &[GenreCount],
    active_playlist_name: &str,
    state: &mut LibraryViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut LibraryRenderOutcome,
) {
    let Some(mut menu) = state.context_menu.take() else {
        return;
    };
    let in_place = config.is_in_place_mode();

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
                .fill(bg_surface())
                .stroke(egui::Stroke::new(1.5_f32, accent_cyan()))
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
                    ui.label(RichText::new(header_lbl).strong().size(12.5).color(accent_cyan()));
                    ui.add_space(4.0);

                    let filter_resp = ui.add(
                        egui::TextEdit::singleline(&mut menu.genre_input)
                            .hint_text(if in_place {
                                "Write genre tag… (type to filter)"
                            } else {
                                "Move to genre… (type to filter)"
                            })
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
                        .fill(bg_elevated())
                        .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                        .rounding(egui::Rounding::same(6.0))
                        .inner_margin(egui::Margin::same(4.0))
                        .show(ui, |ui| {
                            ui.set_min_width(248.0);
                            if filtered.is_empty() {
                                let custom = menu.genre_input.trim();
                                if custom.is_empty() {
                                    ui.label(RichText::new("No genres available").color(text_muted()));
                                } else {
                                    let custom_btn_lbl = if in_place {
                                        format!("+ Write Tag '{custom}'")
                                    } else {
                                        format!("+ Create & Move to '{custom}'")
                                    };
                                    if ui
                                        .button(
                                            RichText::new(custom_btn_lbl)
                                                .strong()
                                                .color(accent_emerald()),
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

                    if ui
                        .selectable_label(
                            false,
                            RichText::new("🏷 Edit All Tags… (E)").color(accent_cyan()),
                        )
                        .clicked()
                    {
                        open_tag_editor(&mut state.tag_editor, tracks, &menu.target_ids);
                        close_menu = true;
                    }

                    if ui
                        .selectable_label(
                            false,
                            RichText::new(format!("🎧 Add to Set ({active_playlist_name})"))
                                .color(accent_emerald()),
                        )
                        .clicked()
                    {
                        outcome.add_to_playlist_ids = menu.target_ids.clone();
                        close_menu = true;
                    }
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
                    ui.separator();
                    let analyze_genre_lbl = if menu.target_ids.len() > 1 {
                        format!("🔬 Analyze Genre ({} tracks)", menu.target_ids.len())
                    } else {
                        "🔬 Analyze Genre".to_string()
                    };
                    if ui
                        .selectable_label(
                            false,
                            RichText::new(analyze_genre_lbl).color(accent_purple()),
                        )
                        .clicked()
                    {
                        outcome.analyze_genre_track_ids = menu.target_ids.clone();
                        close_menu = true;
                    }
                    let analyze_ai_lbl = if menu.target_ids.len() > 1 {
                        format!("🤖 Analyze for AI ({} tracks)", menu.target_ids.len())
                    } else {
                        "🤖 Analyze for AI".to_string()
                    };
                    if ui
                        .selectable_label(
                            false,
                            RichText::new(analyze_ai_lbl).color(accent_pink()),
                        )
                        .clicked()
                    {
                        outcome.analyze_ai_track_ids = menu.target_ids.clone();
                        close_menu = true;
                    }
                    ui.separator();
                    if in_place {
                        if ui
                            .selectable_label(
                                false,
                                RichText::new("🤖 Tag Comment [AI?]").color(accent_purple()),
                            )
                            .clicked()
                        {
                            if let Some(playing_id) = audio.current_track_id() {
                                if menu.target_ids.contains(&playing_id) {
                                    audio.stop();
                                }
                            }
                            engine.send(EngineCommand::TagTracksAsAi {
                                track_ids: menu.target_ids.clone(),
                            });
                            for id in &menu.target_ids {
                                state.selection.checked_ids.remove(id);
                            }
                            close_menu = true;
                        }
                    } else if config.output_dir.is_some()
                        && ui
                            .selectable_label(
                                false,
                                RichText::new("🤖 Move to AI_GENERATED").color(accent_purple()),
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
                            RichText::new("🗑 Move to Recycle Bin").color(accent_amber()),
                        )
                        .clicked()
                    {
                        delete_library_tracks(
                            &menu.target_ids,
                            false,
                            sorted_tracks,
                            sorted_ids,
                            state,
                            config,
                            audio,
                            engine,
                        );
                        close_menu = true;
                    }
                    if ui
                        .selectable_label(
                            false,
                            RichText::new("Delete Permanently…").color(accent_red()),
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

fn render_header_cell(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut LibraryViewState,
    outcome: &mut LibraryRenderOutcome,
    lib_col: Option<LibraryColumn>,
    sort_col: Option<SortColumn>,
    label: &str,
) {
    let active = sort_col.is_some() && state.sort_col == sort_col;
    let arrow = if active {
        if state.sort_asc {
            " ^"
        } else {
            " v"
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

    let hover_tip = if sort_col.is_some() {
        "Click to sort • Right-click header to add/remove columns"
    } else {
        "Right-click header to add/remove columns"
    };

    let lbl_resp = ui
        .add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_text(hover_tip);
    let lbl_resp = if sort_col.is_some() {
        lbl_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        lbl_resp
    };

    let mut toggle_sort = sort_col.is_some() && lbl_resp.clicked();
    lbl_resp.context_menu(|ui| {
        render_column_header_menu(ui, config, state, outcome, lib_col, sort_col);
    });

    let rem = ui.available_size();
    if rem.x > 1.0 && rem.y > 1.0 {
        let fill_resp = ui
            .allocate_response(rem, egui::Sense::click())
            .on_hover_text(hover_tip);
        let fill_resp = if sort_col.is_some() {
            fill_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            fill_resp
        };
        if sort_col.is_some() && fill_resp.clicked() {
            toggle_sort = true;
        }
        fill_resp.context_menu(|ui| {
            render_column_header_menu(ui, config, state, outcome, lib_col, sort_col);
        });
    }

    if toggle_sort {
        if let Some(sc) = sort_col {
            if state.sort_col == Some(sc) {
                state.sort_asc = !state.sort_asc;
            } else {
                state.sort_col = Some(sc);
                state.sort_asc = true;
            }
        }
    }
}

fn render_column_header_menu(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut LibraryViewState,
    outcome: &mut LibraryRenderOutcome,
    clicked_col: Option<LibraryColumn>,
    clicked_sort: Option<SortColumn>,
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

    if let Some(lc) = clicked_col {
        if ui.button(format!("Hide \"{}\"", lc.label())).clicked() {
            config.set_library_column_visible(lc, false);
            if state.sort_col == sort_column_for_library_column(lc) {
                state.sort_col = None;
            }
            outcome.config_changed = true;
            ui.close_menu();
        }
        ui.separator();
    }

    ui.label(
        RichText::new("Visible Columns")
            .strong()
            .size(11.5)
            .color(text_muted()),
    );
    for &c in LibraryColumn::ALL {
        let mut visible = config.is_library_column_visible(c);
        if ui.checkbox(&mut visible, c.label()).changed() {
            config.set_library_column_visible(c, visible);
            if !visible && state.sort_col == sort_column_for_library_column(c) {
                state.sort_col = None;
            }
            outcome.config_changed = true;
        }
    }
    ui.separator();
    if ui.button("Reset to Default Columns").clicked() {
        config.reset_library_columns_to_default();
        if let Some(sc) = state.sort_col {
            if let Some(lc) = library_column_for_sort_column(sc) {
                if !config.is_library_column_visible(lc) {
                    state.sort_col = None;
                }
            }
        }
        outcome.config_changed = true;
        ui.close_menu();
    }
}

fn compare_tracks(a: &TrackRecord, b: &TrackRecord, col: SortColumn, asc: bool) -> Ordering {
    let ord = match col {
        SortColumn::Name => {
            let o = track_display_label(a)
                .to_lowercase()
                .cmp(&track_display_label(b).to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        SortColumn::Genre => {
            let o = a.genre.to_lowercase().cmp(&b.genre.to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        SortColumn::Bpm => compare_opt_f64_missing_last(a.bpm, b.bpm, asc),
        SortColumn::Key => compare_opt_str_missing_last(
            a.musical_key.as_deref(),
            b.musical_key.as_deref(),
            asc,
        ),
        SortColumn::Duration => {
            compare_opt_f64_missing_last(a.duration_secs, b.duration_secs, asc)
        }
        SortColumn::Format => {
            let o = a.extension.to_lowercase().cmp(&b.extension.to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        SortColumn::Album => compare_opt_str_missing_last(a.album.as_deref(), b.album.as_deref(), asc),
        SortColumn::Comment => {
            compare_opt_str_missing_last(a.comment.as_deref(), b.comment.as_deref(), asc)
        }
        SortColumn::Folder => {
            let fa = track_folder_name(a);
            let fb = track_folder_name(b);
            compare_opt_str_missing_last(
                (fa != "-").then_some(fa),
                (fb != "-").then_some(fb),
                asc,
            )
        }
        SortColumn::Source => {
            let o = a
                .genre_source
                .to_lowercase()
                .cmp(&b.genre_source.to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        SortColumn::Size => {
            let o = a.file_size.cmp(&b.file_size);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        SortColumn::DateAdded => {
            let o = a.processed_at.cmp(&b.processed_at);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        SortColumn::Status => {
            let o = status_rank(a.status).cmp(&status_rank(b.status));
            if asc {
                o
            } else {
                o.reverse()
            }
        }
    };
    ord.then_with(|| a.id.cmp(&b.id))
}

fn compare_opt_f64_missing_last(a: Option<f64>, b: Option<f64>, asc: bool) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => {
            if asc {
                x.total_cmp(&y)
            } else {
                y.total_cmp(&x)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_opt_str_missing_last(a: Option<&str>, b: Option<&str>, asc: bool) -> Ordering {
    let a_clean = a.map(str::trim).filter(|s| !s.is_empty());
    let b_clean = b.map(str::trim).filter(|s| !s.is_empty());
    match (a_clean, b_clean) {
        (Some(x), Some(y)) => {
            let o = x.to_lowercase().cmp(&y.to_lowercase());
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn format_bpm(bpm: Option<f64>) -> String {
    match bpm {
        None => "-".to_string(),
        Some(v) => {
            if (v - v.round()).abs() < 0.05 {
                format!("{:.0}", v.round())
            } else {
                format!("{:.1}", v)
            }
        }
    }
}

fn format_duration_col(secs: Option<f64>) -> String {
    match secs {
        None => "-".to_string(),
        Some(s) => format_duration_hms(s),
    }
}

fn format_duration_hms(secs: f64) -> String {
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

fn format_date_added(rfc3339: &str) -> &str {
    if rfc3339.len() >= 10 && rfc3339.is_char_boundary(10) {
        &rfc3339[..10]
    } else {
        rfc3339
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

fn track_folder_name(t: &TrackRecord) -> &str {
    Path::new(&t.file_path)
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("-")
}

fn shared_value<F>(selected: &[&TrackRecord], f: F) -> String
where
    F: Fn(&TrackRecord) -> Option<String>,
{
    let Some(first) = selected.first().and_then(|t| f(t)) else {
        return String::new();
    };
    if selected
        .iter()
        .skip(1)
        .all(|t| f(t).as_deref() == Some(first.as_str()))
    {
        first
    } else {
        String::new()
    }
}

pub(crate) fn open_tag_editor(
    slot: &mut Option<TagEditorState>,
    all_tracks: &[TrackRecord],
    target_ids: &[i64],
) {
    let selected: Vec<&TrackRecord> = all_tracks
        .iter()
        .filter(|t| target_ids.contains(&t.id))
        .collect();
    if selected.is_empty() {
        return;
    }

    let is_bulk = selected.len() > 1;
    let first = selected[0];
    let header_label = if is_bulk {
        format!("Bulk Edit {} Selected Tracks", selected.len())
    } else {
        track_display_label(first)
    };
    let mut exts: BTreeSet<String> = BTreeSet::new();
    for t in &selected {
        exts.insert(t.extension.to_uppercase());
    }
    let format_summary = exts.into_iter().collect::<Vec<_>>().join(" / ");
    let sample_path = if is_bulk {
        format!("{} files selected", selected.len())
    } else {
        first.file_path.clone()
    };

    let genre_fn = |t: &TrackRecord| {
        if t.status == TrackStatus::Unknown && t.raw_tag_genre.is_none() {
            None
        } else {
            t.raw_tag_genre
                .clone()
                .or_else(|| (t.genre != "UNKNOWN").then(|| t.genre.clone()))
        }
    };
    let bpm_fn = |t: &TrackRecord| {
        t.bpm.map(|v| {
            if (v - v.round()).abs() < 0.05 {
                format!("{:.0}", v.round())
            } else {
                format!("{:.1}", v)
            }
        })
    };

    let apply_all = !is_bulk;
    *slot = Some(TagEditorState {
        target_ids: selected.iter().map(|t| t.id).collect(),
        is_bulk,
        header_label,
        format_summary,
        sample_path,
        just_opened: true,
        genre: shared_value(&selected, genre_fn),
        apply_genre: apply_all,
        artist: shared_value(&selected, |t| t.artist.clone()),
        apply_artist: apply_all,
        title: shared_value(&selected, |t| t.title.clone()),
        apply_title: apply_all,
        album: shared_value(&selected, |t| t.album.clone()),
        apply_album: apply_all,
        bpm: shared_value(&selected, bpm_fn),
        apply_bpm: apply_all,
        musical_key: shared_value(&selected, |t| t.musical_key.clone()),
        apply_musical_key: apply_all,
        comment: shared_value(&selected, |t| t.comment.clone()),
        apply_comment: apply_all,
    });
}

#[allow(clippy::too_many_arguments)]
fn render_tag_editor_modal(
    ctx: &egui::Context,
    config: &mut AppConfig,
    library_genres: &[GenreCount],
    state: &mut LibraryViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut LibraryRenderOutcome,
) {
    if render_shared_tag_editor_modal(
        ctx,
        config,
        library_genres,
        &mut state.tag_editor,
        audio,
        engine,
    ) {
        outcome.config_changed = true;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_shared_tag_editor_modal(
    ctx: &egui::Context,
    config: &mut AppConfig,
    library_genres: &[GenreCount],
    slot: &mut Option<TagEditorState>,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> bool {
    let Some(mut ed) = slot.take() else {
        return false;
    };
    let mut config_changed = false;

    let mut close_modal = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close_modal = true;
    }

    let all_genres = collect_all_genres(&config.genre_aliases, library_genres);
    let needle = ed.genre.trim().to_lowercase();
    let genre_matches = filter_genres_by_query(&all_genres, &config.recent_assigned_genres, &needle);

    egui::Window::new("Edit Audio Tags (In-Place)")
        .collapsible(false)
        .resizable(false)
        .fixed_size([520.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(&ed.header_label)
                        .size(14.0)
                        .strong()
                        .color(text_primary()),
                );
                status_pill(ui, &ed.format_summary, accent_cyan());
            });
            ui.label(RichText::new(&ed.sample_path).size(11.0).color(text_muted()));
            ui.add_space(4.0);
            status_pill(
                ui,
                "🔒 Files stay in place - artworks & Serato/Traktor cues are preserved",
                accent_emerald(),
            );
            if ed.is_bulk {
                ui.add_space(3.0);
                ui.label(
                    RichText::new(
                        "Bulk Edit: tick a field to overwrite or clear it across all selected tracks. Unticked fields stay untouched per file.",
                    )
                    .size(11.5)
                    .color(text_muted()),
                );
            }
            ui.add_space(6.0);
            ui.separator();

            egui::Grid::new("tag_editor_fields_grid")
                .num_columns(if ed.is_bulk { 3 } else { 2 })
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    if ed.is_bulk {
                        ui.checkbox(&mut ed.apply_genre, "");
                    }
                    ui.label(RichText::new("Genre:").strong());
                    let genre_resp = ui.add(
                        egui::TextEdit::singleline(&mut ed.genre)
                            .hint_text("e.g. Melodic House & Techno")
                            .desired_width(330.0),
                    );
                    if ed.just_opened {
                        genre_resp.request_focus();
                        ed.just_opened = false;
                    }
                    if genre_resp.changed() && ed.is_bulk {
                        ed.apply_genre = true;
                    }
                    ui.end_row();

                    if ed.is_bulk {
                        ui.checkbox(&mut ed.apply_artist, "");
                    }
                    ui.label("Artist:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut ed.artist)
                                .hint_text("Track artist")
                                .desired_width(330.0),
                        )
                        .changed()
                        && ed.is_bulk
                    {
                        ed.apply_artist = true;
                    }
                    ui.end_row();

                    if ed.is_bulk {
                        ui.checkbox(&mut ed.apply_title, "");
                    }
                    ui.label("Title:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut ed.title)
                                .hint_text("Track title")
                                .desired_width(330.0),
                        )
                        .changed()
                        && ed.is_bulk
                    {
                        ed.apply_title = true;
                    }
                    ui.end_row();

                    if ed.is_bulk {
                        ui.checkbox(&mut ed.apply_album, "");
                    }
                    ui.label("Album:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut ed.album)
                                .hint_text("Album / EP / Release")
                                .desired_width(330.0),
                        )
                        .changed()
                        && ed.is_bulk
                    {
                        ed.apply_album = true;
                    }
                    ui.end_row();

                    if ed.is_bulk {
                        ui.checkbox(&mut ed.apply_bpm, "");
                    }
                    ui.label("BPM:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut ed.bpm)
                                .hint_text("e.g. 128 or 126.5")
                                .desired_width(140.0),
                        )
                        .changed()
                        && ed.is_bulk
                    {
                        ed.apply_bpm = true;
                    }
                    ui.end_row();

                    if ed.is_bulk {
                        ui.checkbox(&mut ed.apply_musical_key, "");
                    }
                    ui.label("Key:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut ed.musical_key)
                                .hint_text("e.g. 8A, Am, F#m")
                                .desired_width(140.0),
                        )
                        .changed()
                        && ed.is_bulk
                    {
                        ed.apply_musical_key = true;
                    }
                    ui.end_row();

                    if ed.is_bulk {
                        ui.checkbox(&mut ed.apply_comment, "");
                    }
                    ui.label("Comment:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut ed.comment)
                                .hint_text("DJ notes / energy / tags")
                                .desired_width(330.0),
                        )
                        .changed()
                        && ed.is_bulk
                    {
                        ed.apply_comment = true;
                    }
                    ui.end_row();
                });

            if !genre_matches.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Quick Genre Suggestions:")
                        .size(11.0)
                        .color(text_muted()),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    for g in genre_matches.iter().take(10) {
                        if ui
                            .small_button(RichText::new(g).size(11.0).color(genre_color(g)))
                            .clicked()
                        {
                            ed.genre = g.clone();
                            ed.apply_genre = true;
                        }
                    }
                });
            }

            ui.add_space(8.0);
            let bpm_valid = !ed.apply_bpm
                || ed.bpm.trim().is_empty()
                || muz_core::parse_bpm_tag(ed.bpm.trim()).is_some();
            if !bpm_valid {
                ui.label(
                    RichText::new("BPM must be a number between 30 and 300 (or leave blank to clear)")
                        .size(11.5)
                        .color(accent_red()),
                );
            }

            let any_applied = !ed.is_bulk
                || ed.apply_genre
                || ed.apply_artist
                || ed.apply_title
                || ed.apply_album
                || ed.apply_bpm
                || ed.apply_musical_key
                || ed.apply_comment;

            ui.horizontal(|ui| {
                ui.add_enabled_ui(bpm_valid && any_applied, |ui| {
                    if ui
                        .button(
                            RichText::new("✓ Save Tags In-Place")
                                .strong()
                                .color(accent_emerald()),
                        )
                        .clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if ed.target_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        let patch = TagEditPatch {
                            genre: TagFieldEdit::from_optional_input(ed.apply_genre, &ed.genre),
                            artist: TagFieldEdit::from_optional_input(ed.apply_artist, &ed.artist),
                            title: TagFieldEdit::from_optional_input(ed.apply_title, &ed.title),
                            album: TagFieldEdit::from_optional_input(ed.apply_album, &ed.album),
                            bpm: TagFieldEdit::from_optional_input(ed.apply_bpm, &ed.bpm),
                            musical_key: TagFieldEdit::from_optional_input(
                                ed.apply_musical_key,
                                &ed.musical_key,
                            ),
                            comment: TagFieldEdit::from_optional_input(
                                ed.apply_comment,
                                &ed.comment,
                            ),
                        };
                        if let TagFieldEdit::Set(ref g) = patch.genre {
                            config.record_recent_genre(g);
                            config_changed = true;
                        }
                        engine.send(EngineCommand::EditTracksTags {
                            track_ids: ed.target_ids.clone(),
                            patch,
                        });
                        close_modal = true;
                    }
                });
                if ui.button("Cancel").clicked() {
                    close_modal = true;
                }
            });
        });

    if !close_modal {
        *slot = Some(ed);
    }
    config_changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_track(id: i64, bpm: Option<f64>, duration_secs: Option<f64>) -> TrackRecord {
        TrackRecord {
            id,
            file_path: format!("C:/music/{id}.mp3"),
            original_path: format!("C:/dl/{id}.mp3"),
            source_zip: None,
            file_name: format!("{id}.mp3"),
            extension: "mp3".to_string(),
            file_size: 1000,
            blake3_hash: None,
            genre: "Techno".to_string(),
            genre_source: "ID3 Tag".to_string(),
            raw_tag_genre: None,
            artist: None,
            title: None,
            album: None,
            bpm,
            duration_secs,
            comment: None,
            musical_key: None,
            file_mtime: None,
            status: TrackStatus::Sorted,
            duplicate_of_path: None,
            processed_at: "2026-12-06T03:00:00Z".to_string(),
            batch_id: "b1".to_string(),
        }
    }

    #[test]
    fn bpm_and_duration_sorting_keeps_none_at_bottom_in_both_directions() {
        let t1 = stub_track(1, Some(140.0), Some(300.0));
        let t2 = stub_track(2, None, None);
        let t3 = stub_track(3, Some(124.0), Some(420.0));

        let mut list = [&t1, &t2, &t3];
        list.sort_by(|a, b| compare_tracks(a, b, SortColumn::Bpm, true));
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3, 1, 2]);

        list.sort_by(|a, b| compare_tracks(a, b, SortColumn::Bpm, false));
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 3, 2]);

        list.sort_by(|a, b| compare_tracks(a, b, SortColumn::Duration, true));
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 3, 2]);

        list.sort_by(|a, b| compare_tracks(a, b, SortColumn::Duration, false));
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3, 1, 2]);
    }

    #[test]
    fn bpm_and_duration_formatting_covers_whole_fractional_hours_and_missing() {
        assert_eq!(format_bpm(None), "-");
        assert_eq!(format_bpm(Some(128.0)), "128");
        assert_eq!(format_bpm(Some(128.5)), "128.5");
        assert_eq!(format_duration_col(None), "-");
        assert_eq!(format_duration_col(Some(342.0)), "05:42");
        assert_eq!(format_duration_col(Some(3855.0)), "1:04:15");
    }

    #[test]
    fn library_column_visibility_toggle_deduplicates_and_preserves_canonical_order() {
        let mut cfg = AppConfig::default();
        assert!(cfg.is_library_column_visible(LibraryColumn::Bpm));
        assert!(cfg.is_library_column_visible(LibraryColumn::Duration));
        assert!(!cfg.is_library_column_visible(LibraryColumn::Format));

        // Add Format and DateAdded twice to verify deduplication & canonical order
        cfg.set_library_column_visible(LibraryColumn::DateAdded, true);
        cfg.set_library_column_visible(LibraryColumn::Format, true);
        cfg.set_library_column_visible(LibraryColumn::Format, true);

        let cols = cfg.visible_library_columns();
        assert_eq!(
            cols,
            vec![
                LibraryColumn::Genre,
                LibraryColumn::Bpm,
                LibraryColumn::Duration,
                LibraryColumn::Format,
                LibraryColumn::Source,
                LibraryColumn::Size,
                LibraryColumn::DateAdded,
                LibraryColumn::Status,
                LibraryColumn::Actions,
            ]
        );

        cfg.set_library_column_visible(LibraryColumn::Source, false);
        assert!(!cfg.is_library_column_visible(LibraryColumn::Source));

        cfg.reset_library_columns_to_default();
        assert_eq!(
            cfg.visible_library_columns(),
            muz_core::default_library_visible_columns()
        );
    }
}
