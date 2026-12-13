use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use egui::{Color32, Margin, ProgressBar, RichText, Rounding, ScrollArea, Stroke, Ui};
use muz_core::{
    classify_genre_similarity, find_similar_genre_pairs, find_similar_genres_for, genre_pair_key,
    is_utility_bucket_name, normalize_genre_key, resolve_existing_genre_dir, ActivityRecord,
    AppConfig, DashboardStats, EngineCommand, EngineHandle, GenreCount, GenreSimilarityKind,
    SimilarGenrePair, TaskProgress, TrackFilter, MUSIC_ROOT_FOLDER,
};

use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_purple, accent_red, bg_elevated,
    border_subtle, format_bytes, full_width_card, list_text_secondary_size, list_text_size,
    prominent_search_bar, responsive_split_bar, status_pill, text_muted, text_on_accent,
    text_on_primary_accent, text_primary, ui_icon_button, UiIcon,
};
use crate::views::genre_ui::{genre_family_for_config, genre_matches_keyword, group_genres_by_family};

#[derive(Default)]
pub enum DashboardAction {
    #[default]
    None,
    OpenGenresInLibrary(Vec<String>),
    OpenLibraryFilter(TrackFilter),
    OpenZipCleanup,
    OpenReGenre,
    OpenReGenreForGenre(String),
    OpenAiDetectForGenre(String),
    ToggleGroupByFamily,
    TidyOutputFolders,
    ClearActivityLog,
}

#[derive(Default)]
pub struct DashboardViewState {
    pub family_manager_open: bool,
    pub family_manager_focus: Option<String>,
    pub family_name_drafts: HashMap<String, String>,
    pub family_keywords_drafts: HashMap<String, String>,
    pub drafts_dirty_sync: bool,
    pub new_family_modal_open: bool,
    pub new_family_name: String,
    pub new_family_keywords: String,
    pub new_family_assign_genre: Option<String>,
    pub new_family_just_opened: bool,
    pub rename_family_target: Option<String>,
    pub rename_family_input: String,
    pub rename_family_just_opened: bool,
    pub merge_genre_source: Option<(String, usize)>,
    pub merge_genre_target_input: String,
    pub merge_genre_add_alias: bool,
    pub merge_genre_write_tags: bool,
    pub merge_genre_just_opened: bool,
    pub similar_genres_modal_open: bool,
    pub similar_pair_swapped: HashSet<String>,
}

impl DashboardViewState {
    pub fn open_family_manager(&mut self, focus: Option<String>) {
        self.family_manager_open = true;
        self.family_manager_focus = focus;
        self.drafts_dirty_sync = true;
    }

    pub fn open_new_family_modal(&mut self, assign_genre: Option<String>) {
        self.new_family_modal_open = true;
        self.new_family_name.clear();
        self.new_family_keywords.clear();
        self.new_family_assign_genre = assign_genre;
        self.new_family_just_opened = true;
    }

    pub fn open_rename_family_modal(&mut self, family_name: &str) {
        self.rename_family_target = Some(family_name.to_string());
        self.rename_family_input = family_name.to_string();
        self.rename_family_just_opened = true;
    }

    pub fn open_merge_genre_modal(
        &mut self,
        source_genre: &str,
        track_count: usize,
        music_genres: &[GenreCount],
        default_write_tags: bool,
        ignored_pairs: &[String],
    ) {
        let suggested = find_similar_genres_for(source_genre, music_genres, ignored_pairs)
            .into_iter()
            .next()
            .map(|(g, _, _, _)| g)
            .unwrap_or_default();
        self.merge_genre_source = Some((source_genre.to_string(), track_count));
        self.merge_genre_target_input = suggested;
        self.merge_genre_add_alias = true;
        self.merge_genre_write_tags = default_write_tags;
        self.merge_genre_just_opened = true;
    }
}

#[derive(Debug, Clone)]
pub struct MergeGenreRequest {
    pub source_genre: String,
    pub target_genre: String,
    pub add_alias: bool,
    pub write_tags: bool,
}

#[derive(Default)]
pub struct DashboardOutcome {
    pub action: DashboardAction,
    pub config_changed: bool,
    pub merge_genres: Vec<MergeGenreRequest>,
    pub cleanup_empty_folders: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn render_dashboard(
    ui: &mut Ui,
    config: &mut AppConfig,
    stats: &DashboardStats,
    genres: &[GenreCount],
    legacy_root_genre_count: usize,
    errored_zip_count: usize,
    regene_pending_count: usize,
    merge_task: Option<&TaskProgress>,
    activity: &[ActivityRecord],
    activity_filter: &mut String,
    focus_activity_search_requested: &mut bool,
    state: &mut DashboardViewState,
    engine: &EngineHandle,
) -> DashboardOutcome {
    let mut outcome = DashboardOutcome::default();
    let mut action = DashboardAction::None;
    let in_place = config.is_in_place_mode();

    // Setup callout if folders aren't picked yet
    if in_place && config.output_dir.is_none() {
        full_width_card(ui, |ui| {
            ui.label(
                RichText::new("Welcome to DJ Tag-Only Mode")
                    .size(16.0)
                    .strong()
                    .color(accent_emerald()),
            );
            ui.label(
                RichText::new(
                    "Select your existing Rekordbox / Serato / Traktor music library folder in the top bar, then click Scan Library. Files stay completely untouched in their original folders - only embedded audio tags are updated.",
                )
                .color(text_muted()),
            );
        });
        ui.add_space(8.0);
    } else if !in_place && (config.watch_dir.is_none() || config.output_dir.is_none()) {
        full_width_card(ui, |ui| {
            ui.label(
                RichText::new("Welcome to MuzJetter")
                    .size(16.0)
                    .strong()
                    .color(accent_cyan()),
            );
            ui.label(
                RichText::new(
                    "Select a Watch Folder (your music downloads) and an Output Folder in the top bar, then click Scan Now or enable Auto-Watch.",
                )
                .color(text_muted()),
            );
        });
        ui.add_space(8.0);
    }

    // KPI Summary Cards (collapse to 2 rows on narrow viewports so cards never crush)
    let kpi_single_row = ui.available_width() >= 700.0;
    if in_place {
        let pending_color = if regene_pending_count > 0 {
            accent_purple()
        } else {
            text_muted()
        };
        let pending_str = regene_pending_count.to_string();
        if kpi_single_row {
            ui.columns(4, |cols| {
                kpi_card(
                    &mut cols[0],
                    "Tagged Tracks",
                    &stats.sorted_tracks.to_string(),
                    accent_emerald(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
                kpi_card(
                    &mut cols[1],
                    "Genres Found",
                    &stats.distinct_genres.to_string(),
                    accent_cyan(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
                kpi_card(
                    &mut cols[2],
                    "Untagged",
                    &stats.unknown_tracks.to_string(),
                    accent_amber(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Unknown),
                );
                kpi_card(
                    &mut cols[3],
                    "Re-genre Pending",
                    &pending_str,
                    pending_color,
                    || action = DashboardAction::OpenReGenre,
                );
            });
        } else {
            ui.columns(2, |cols| {
                kpi_card(
                    &mut cols[0],
                    "Tagged Tracks",
                    &stats.sorted_tracks.to_string(),
                    accent_emerald(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
                kpi_card(
                    &mut cols[1],
                    "Genres Found",
                    &stats.distinct_genres.to_string(),
                    accent_cyan(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
            });
            ui.add_space(6.0);
            ui.columns(2, |cols| {
                kpi_card(
                    &mut cols[0],
                    "Untagged",
                    &stats.unknown_tracks.to_string(),
                    accent_amber(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Unknown),
                );
                kpi_card(
                    &mut cols[1],
                    "Re-genre Pending",
                    &pending_str,
                    pending_color,
                    || action = DashboardAction::OpenReGenre,
                );
            });
        }
    } else {
        let pending_zips_val = format!(
            "{} ({})",
            stats.pending_zips_count,
            format_bytes(stats.pending_zips_bytes)
        );
        let pending_zips_col = if stats.pending_zips_count > 0 {
            accent_amber()
        } else {
            text_muted()
        };
        if kpi_single_row {
            ui.columns(5, |cols| {
                kpi_card(
                    &mut cols[0],
                    "Sorted Tracks",
                    &stats.sorted_tracks.to_string(),
                    accent_emerald(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
                kpi_card(
                    &mut cols[1],
                    "Genres Found",
                    &stats.distinct_genres.to_string(),
                    accent_cyan(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
                kpi_card(
                    &mut cols[2],
                    "UNKNOWN",
                    &stats.unknown_tracks.to_string(),
                    accent_amber(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Unknown),
                );
                kpi_card(
                    &mut cols[3],
                    "DUPES",
                    &stats.dupe_tracks.to_string(),
                    accent_purple(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Dupe),
                );
                kpi_card(
                    &mut cols[4],
                    "Pending ZIPs",
                    &pending_zips_val,
                    pending_zips_col,
                    || action = DashboardAction::OpenZipCleanup,
                );
            });
        } else {
            ui.columns(3, |cols| {
                kpi_card(
                    &mut cols[0],
                    "Sorted Tracks",
                    &stats.sorted_tracks.to_string(),
                    accent_emerald(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
                kpi_card(
                    &mut cols[1],
                    "Genres Found",
                    &stats.distinct_genres.to_string(),
                    accent_cyan(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
                );
                kpi_card(
                    &mut cols[2],
                    "UNKNOWN",
                    &stats.unknown_tracks.to_string(),
                    accent_amber(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Unknown),
                );
            });
            ui.add_space(6.0);
            ui.columns(2, |cols| {
                kpi_card(
                    &mut cols[0],
                    "DUPES",
                    &stats.dupe_tracks.to_string(),
                    accent_purple(),
                    || action = DashboardAction::OpenLibraryFilter(TrackFilter::Dupe),
                );
                kpi_card(
                    &mut cols[1],
                    "Pending ZIPs",
                    &pending_zips_val,
                    pending_zips_col,
                    || action = DashboardAction::OpenZipCleanup,
                );
            });
        }
    }

    ui.add_space(10.0);

    // Quick-access bar separating Utility Folders from Genre Folders (Organizer mode only)
    if !in_place {
    if let Some(ref out) = config.output_dir {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Output Buckets:")
                        .size(12.5)
                        .strong()
                        .color(text_muted()),
                );
                let music_dir = out.join(MUSIC_ROOT_FOLDER);
                if ui
                    .add_enabled(
                        music_dir.exists(),
                        egui::Button::new(RichText::new("📁 MUSIC").strong().color(accent_cyan()))
                            .small(),
                    )
                    .on_hover_text(if music_dir.exists() {
                        format!("Open {}", music_dir.display())
                    } else {
                        "Created automatically when sorting tracks".to_string()
                    })
                    .clicked()
                {
                    open_in_explorer(&music_dir);
                }

                for bucket in [
                    "SETS",
                    "DUPES",
                    "UNKNOWN",
                    "ERRORED",
                    "LOOPS",
                    "AI_GENERATED",
                    "SAMPLEPACKS",
                    "APPS",
                ] {
                    let dir = out.join(bucket);
                    let count_opt = if bucket == "ERRORED" {
                        Some(errored_zip_count)
                    } else if bucket == "DUPES" {
                        Some(stats.dupe_tracks)
                    } else if bucket == "UNKNOWN" {
                        Some(stats.unknown_tracks)
                    } else {
                        genres
                            .iter()
                            .find(|g| g.genre.eq_ignore_ascii_case(bucket))
                            .map(|g| g.count)
                    };
                    let lbl = match count_opt {
                        Some(n) if n > 0 => format!("📁 {bucket} ({n})"),
                        _ => format!("📁 {bucket}"),
                    };
                    let color = if bucket == "ERRORED" && errored_zip_count > 0 {
                        accent_red()
                    } else if bucket == "UNKNOWN" && stats.unknown_tracks > 0 {
                        accent_amber()
                    } else if bucket == "DUPES" && stats.dupe_tracks > 0 {
                        accent_purple()
                    } else {
                        text_primary()
                    };
                    if ui
                        .add_enabled(
                            dir.exists(),
                            egui::Button::new(RichText::new(lbl).color(color)).small(),
                        )
                        .on_hover_text(if dir.exists() {
                            format!("Open {}", dir.display())
                        } else {
                            format!("{bucket} folder not created yet")
                        })
                        .clicked()
                    {
                        open_in_explorer(&dir);
                    }
                }
            });
        });
        ui.add_space(8.0);
    }
    }

    let music_genres: Vec<GenreCount> = if in_place {
        genres.to_vec()
    } else {
        genres
            .iter()
            .filter(|g| !is_utility_bucket_name(&g.genre))
            .cloned()
            .collect()
    };

    let mut config_changed = false;
    let similar_pairs =
        find_similar_genre_pairs(&music_genres, &config.ignored_similar_genre_pairs);

    // Split main dashboard into Genre Breakdown & Activity Feed (stacks cleanly when narrow)
    if ui.available_width() >= 760.0 {
        // Reserve 24px for card_frame() top+bottom inner margin (12+12) + 4px bottom cushion
        let shared_inner_h = (ui.available_height() - 28.0).max(200.0);
        ui.columns(2, |cols| {
            render_genre_breakdown_card(
                &mut cols[0],
                config,
                &music_genres,
                &similar_pairs,
                legacy_root_genre_count,
                merge_task,
                Some(shared_inner_h),
                in_place,
                state,
                &mut outcome,
                &mut action,
                &mut config_changed,
            );
            render_activity_log_card(
                &mut cols[1],
                activity,
                activity_filter,
                focus_activity_search_requested,
                Some(shared_inner_h),
                in_place,
                engine,
                &mut action,
            );
        });
    } else {
        render_genre_breakdown_card(
            ui,
            config,
            &music_genres,
            &similar_pairs,
            legacy_root_genre_count,
            merge_task,
            None,
            in_place,
            state,
            &mut outcome,
            &mut action,
            &mut config_changed,
        );
        ui.add_space(8.0);
        render_activity_log_card(
            ui,
            activity,
            activity_filter,
            focus_activity_search_requested,
            None,
            in_place,
            engine,
            &mut action,
        );
    }

    render_family_manager_modal(ui.ctx(), config, &music_genres, state, &mut config_changed);
    render_rename_family_modal(ui.ctx(), config, state, &mut config_changed);
    render_new_family_modal(ui.ctx(), config, state, &mut config_changed);
    if let Some(merge_req) = render_merge_genre_modal(ui.ctx(), &music_genres, in_place, state) {
        outcome.merge_genres.push(merge_req);
    }
    render_similar_genres_modal(
        ui.ctx(),
        config,
        &similar_pairs,
        merge_task,
        in_place,
        state,
        &mut outcome,
        &mut config_changed,
    );

    outcome.action = action;
    outcome.config_changed = config_changed;
    outcome
}

#[allow(clippy::too_many_arguments)]
fn render_genre_breakdown_card(
    ui: &mut Ui,
    config: &mut AppConfig,
    music_genres: &[GenreCount],
    similar_pairs: &[SimilarGenrePair],
    legacy_root_genre_count: usize,
    merge_task: Option<&TaskProgress>,
    fixed_inner_height: Option<f32>,
    in_place: bool,
    state: &mut DashboardViewState,
    outcome: &mut DashboardOutcome,
    action: &mut DashboardAction,
    config_changed: &mut bool,
) {
    full_width_card(ui, |ui| {
        let content_start_y = ui.cursor().top();
        if let Some(inner_h) = fixed_inner_height {
            ui.set_min_height(inner_h);
        }
        let mut toggle_fam = false;
        let mut open_folder = false;
        let fam_on = config.group_genres_by_family;
        let has_output = config.output_dir.is_some();

        responsive_split_bar(
            ui,
            "dashboard_genre_header",
            420.0,
            |ui| {
                ui.label(
                    RichText::new(if in_place {
                        "Genres in Library"
                    } else {
                        "Genre Folders (MUSIC)"
                    })
                    .size(15.0)
                    .strong()
                    .color(text_primary()),
                );
            },
            |ui| {
                let fam_btn = egui::Button::new(if fam_on {
                    RichText::new("🌳 Families")
                        .strong()
                        .color(text_on_primary_accent())
                } else {
                    RichText::new("🌳 Families").color(text_muted())
                })
                .fill(if fam_on { accent_cyan() } else { bg_elevated() })
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    if fam_on { accent_cyan() } else { border_subtle() },
                ))
                .wrap_mode(egui::TextWrapMode::Extend);
                if ui
                    .add(fam_btn)
                    .on_hover_text(
                        "Virtual UI grouping by Genre Family (keeps flat genre folders untouched inside MUSIC\\)",
                    )
                    .clicked()
                {
                    toggle_fam = true;
                }
                if !similar_pairs.is_empty() {
                    let sim_btn = egui::Button::new(
                        RichText::new(format!("⚠ {} Similar", similar_pairs.len()))
                            .strong()
                            .color(text_on_accent()),
                    )
                    .fill(accent_amber())
                    .wrap_mode(egui::TextWrapMode::Extend);
                    if ui
                        .add(sim_btn)
                        .on_hover_text(
                            "Review & merge duplicate or similarly named genre folders",
                        )
                        .clicked()
                    {
                        state.similar_genres_modal_open = true;
                    }
                }
                if fam_on
                    && ui
                        .small_button("⚙ Edit Families")
                        .on_hover_text("Customize top-level genre families, keywords, and manual assignments")
                        .clicked()
                {
                    state.open_family_manager(None);
                }
                if has_output {
                    let btn_lbl = if in_place {
                        "Open Library Folder"
                    } else {
                        "Open MUSIC Folder"
                    };
                    if ui.small_button(btn_lbl).clicked() {
                        open_folder = true;
                    }
                }
            },
        );

        if toggle_fam {
            *action = DashboardAction::ToggleGroupByFamily;
        }
        if open_folder {
            if let Some(ref out) = config.output_dir {
                let music_dir = out.join(MUSIC_ROOT_FOLDER);
                let target = if !in_place && music_dir.exists() {
                    &music_dir
                } else {
                    out.as_path()
                };
                open_in_explorer(target);
            }
        }

        if !in_place && legacy_root_genre_count > 0 {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{legacy_root_genre_count} older root genre folder(s) outside MUSIC\\"
                    ))
                    .size(11.5)
                    .color(accent_amber()),
                );
                if ui
                    .small_button(
                        RichText::new("📁 Tidy into MUSIC\\")
                            .strong()
                            .color(accent_emerald()),
                    )
                    .on_hover_text(
                        "Move existing root genre folders into MUSIC\\ while keeping APPS/DUPES/ERRORED/LOOPS/SAMPLEPACKS/SETS/UNKNOWN separated at top level",
                    )
                    .clicked()
                {
                    *action = DashboardAction::TidyOutputFolders;
                }
            });
        }
        ui.separator();

        if let Some(task) = merge_task {
            render_inline_merge_progress(ui, task);
            ui.add_space(6.0);
        }

        if music_genres.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("No sorted genre folders yet. Run a scan to organize your tracks.")
                    .color(text_muted()),
            );
        } else {
            let scroll_h = match fixed_inner_height {
                Some(inner_h) => (inner_h - (ui.cursor().top() - content_start_y)).max(80.0),
                None => 320.0,
            };
            let mut scroll = ScrollArea::vertical()
                .id_salt("dashboard_genres_scroll")
                .max_height(scroll_h);
            if fixed_inner_height.is_some() {
                scroll = scroll
                    .min_scrolled_height(scroll_h)
                    .auto_shrink([false, false]);
            }
            scroll.show(ui, |ui| {
                    if config.group_genres_by_family {
                        let families = group_genres_by_family(music_genres, config);
                        let default_open = families.len() <= 4;
                        let family_count = families.len();
                        for (family_name, total_tracks, items) in families {
                            let all_subgenres: Vec<String> =
                                items.iter().map(|i| i.genre.clone()).collect();
                            let is_builtin_other = family_name.eq_ignore_ascii_case("Other")
                                || family_name.eq_ignore_ascii_case("Special / Holding");
                            let can_move_up = !is_builtin_other
                                && config
                                    .genre_families
                                    .iter()
                                    .position(|f| f.name.eq_ignore_ascii_case(&family_name))
                                    .is_some_and(|idx| idx > 0);
                            let can_move_down = !is_builtin_other
                                && config
                                    .genre_families
                                    .iter()
                                    .position(|f| f.name.eq_ignore_ascii_case(&family_name))
                                    .is_some_and(|idx| idx + 1 < config.genre_families.len());

                            let header_resp = egui::CollapsingHeader::new(
                                RichText::new(format!(
                                    "{family_name} ({total_tracks} track{} across {})",
                                    if total_tracks == 1 { "" } else { "s" },
                                    items.len()
                                ))
                                .strong()
                                .color(accent_cyan()),
                            )
                            .id_salt(("genre_family", &family_name))
                            .default_open(default_open || family_count <= 4)
                            .show(ui, |ui| {
                                if ui
                                    .small_button(format!(
                                        "Filter all {family_name} ({total_tracks}) in LIBRARY"
                                    ))
                                    .clicked()
                                {
                                    *action = DashboardAction::OpenGenresInLibrary(
                                        all_subgenres.clone(),
                                    );
                                }
                                for g in &items {
                                    render_genre_row(
                                        ui,
                                        g,
                                        music_genres,
                                        config,
                                        in_place,
                                        state,
                                        outcome,
                                        action,
                                        config_changed,
                                    );
                                }
                            });

                            header_resp.header_response.context_menu(|ui| {
                                if ui
                                    .button(format!(
                                        "🎵 Filter all \"{family_name}\" ({total_tracks}) in LIBRARY"
                                    ))
                                    .clicked()
                                {
                                    *action = DashboardAction::OpenGenresInLibrary(
                                        all_subgenres.clone(),
                                    );
                                    ui.close_menu();
                                }
                                ui.separator();
                                if !is_builtin_other {
                                    if ui.button("✏ Rename Family…").clicked() {
                                        state.open_rename_family_modal(&family_name);
                                        ui.close_menu();
                                    }
                                    if ui.button("🏷 Edit Family Keywords…").clicked() {
                                        state.open_family_manager(Some(family_name.clone()));
                                        ui.close_menu();
                                    }
                                    if can_move_up
                                        && ui.button("↑ Move Priority Up").clicked()
                                    {
                                        if config.move_genre_family(&family_name, -1) {
                                            *config_changed = true;
                                        }
                                        ui.close_menu();
                                    }
                                    if can_move_down
                                        && ui.button("↓ Move Priority Down").clicked()
                                    {
                                        if config.move_genre_family(&family_name, 1) {
                                            *config_changed = true;
                                        }
                                        ui.close_menu();
                                    }
                                    if ui
                                        .button(
                                            RichText::new("🗑 Delete Family").color(accent_red()),
                                        )
                                        .on_hover_text(
                                            "Removes this virtual family grouping (never deletes audio files)",
                                        )
                                        .clicked()
                                    {
                                        if config.delete_genre_family(&family_name) {
                                            *config_changed = true;
                                        }
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                }
                                if ui
                                    .button(
                                        RichText::new("➕ Create New Family…")
                                            .color(accent_emerald()),
                                    )
                                    .clicked()
                                {
                                    state.open_new_family_modal(None);
                                    ui.close_menu();
                                }
                                if ui.button("⚙ Manage All Families…").clicked() {
                                    state.open_family_manager(None);
                                    ui.close_menu();
                                }
                                if ui
                                    .button("↺ Reset Families to Defaults")
                                    .clicked()
                                {
                                    config.reset_genre_families_to_defaults();
                                    state.drafts_dirty_sync = true;
                                    *config_changed = true;
                                    ui.close_menu();
                                }
                            });
                        }
                    } else {
                        for g in music_genres {
                            render_genre_row(
                                ui,
                                g,
                                music_genres,
                                config,
                                in_place,
                                state,
                                outcome,
                                action,
                                config_changed,
                            );
                        }
                    }
                });
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_activity_log_card(
    ui: &mut Ui,
    activity: &[ActivityRecord],
    activity_filter: &mut String,
    focus_activity_search_requested: &mut bool,
    fixed_inner_height: Option<f32>,
    in_place: bool,
    engine: &EngineHandle,
    action: &mut DashboardAction,
) {
    full_width_card(ui, |ui| {
        let content_start_y = ui.cursor().top();
        if let Some(inner_h) = fixed_inner_height {
            ui.set_min_height(inner_h);
        }
        let mut undo_clicked = false;
        let mut clear_clicked = false;
        let has_activity = !activity.is_empty();

        responsive_split_bar(
            ui,
            "dashboard_activity_header",
            420.0,
            |ui| {
                ui.label(
                    RichText::new(if in_place {
                        "Tag Edit Log"
                    } else {
                        "Activity Log"
                    })
                    .size(15.0)
                    .strong()
                    .color(text_primary()),
                );
            },
            |ui| {
                if !in_place
                    && ui
                        .button("Undo Last Batch")
                        .on_hover_text(
                            "Restore loose audio files moved in the most recent batch",
                        )
                        .clicked()
                {
                    undo_clicked = true;
                }
                ui.add_enabled_ui(has_activity, |ui| {
                    if ui
                        .button(RichText::new("Clear Log").color(accent_amber()))
                        .on_hover_text(
                            "Clear activity log entries (does not affect tracks or Undo Last Batch)",
                        )
                        .clicked()
                    {
                        clear_clicked = true;
                    }
                });
            },
        );

        if undo_clicked {
            engine.send(EngineCommand::UndoLastBatch);
        }
        if clear_clicked {
            *action = DashboardAction::ClearActivityLog;
        }

        ui.add_space(4.0);
        prominent_search_bar(
            ui,
            "dashboard_activity_search",
            activity_filter,
            "Search activity log… (F3)",
            focus_activity_search_requested,
            180.0,
            340.0,
        );
        ui.add_space(2.0);
        ui.separator();

        let needle = activity_filter.trim().to_lowercase();
        let scroll_h = match fixed_inner_height {
            Some(inner_h) => (inner_h - (ui.cursor().top() - content_start_y)).max(80.0),
            None => 320.0,
        };
        let mut scroll = ScrollArea::vertical()
            .id_salt("dashboard_activity_scroll")
            .max_height(scroll_h);
        if fixed_inner_height.is_some() {
            scroll = scroll
                .min_scrolled_height(scroll_h)
                .auto_shrink([false, false]);
        }
        scroll.show(ui, |ui| {
                let mut shown = 0usize;
                for item in activity {
                    if !needle.is_empty()
                        && !item.message.to_lowercase().contains(&needle)
                        && !item.action.to_lowercase().contains(&needle)
                    {
                        continue;
                    }
                    shown += 1;
                    let color = match item.level.as_str() {
                        "error" => accent_red(),
                        "warn" => accent_amber(),
                        _ => accent_emerald(),
                    };
                    let short_ts = item
                        .timestamp
                        .get(11..19)
                        .unwrap_or(&item.timestamp);

                    let row_font = list_text_size();
                    let sub_font = list_text_secondary_size();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(short_ts)
                                .monospace()
                                .size(sub_font)
                                .color(text_muted()),
                        );
                        ui.label(
                            RichText::new(format!("[{}]", item.action))
                                .size(sub_font)
                                .strong()
                                .color(color),
                        );
                        ui.label(RichText::new(&item.message).size(row_font));
                    });
                }
                if shown == 0 {
                    ui.label(RichText::new("No matching activity entries.").color(text_muted()));
                }
            });
    });
}

fn kpi_card(
    ui: &mut Ui,
    title: &str,
    value: &str,
    accent: Color32,
    mut on_click: impl FnMut(),
) {
    let resp = full_width_card(ui, |ui| {
            ui.set_min_height(64.0);
            ui.label(RichText::new(title).size(11.5).color(text_muted()));
            ui.add_space(4.0);
            ui.label(RichText::new(value).size(20.0).strong().color(accent));
        })
        .response
        .interact(egui::Sense::click());
    if resp.clicked() {
        on_click();
    }
}

#[allow(clippy::too_many_arguments)]
fn render_genre_row(
    ui: &mut Ui,
    g: &GenreCount,
    music_genres: &[GenreCount],
    config: &mut AppConfig,
    in_place: bool,
    state: &mut DashboardViewState,
    outcome: &mut DashboardOutcome,
    action: &mut DashboardAction,
    config_changed: &mut bool,
) {
    let output_dir = config.output_dir.clone();
    let current_fam = genre_family_for_config(&g.genre, config);
    let has_override = config.has_genre_family_override(&g.genre);
    let family_names: Vec<String> = config
        .genre_families
        .iter()
        .map(|f| f.name.clone())
        .collect();

    ui.horizontal(|ui| {
        let lbl_resp = ui
            .selectable_label(
                false,
                RichText::new(&g.genre).size(list_text_size()).strong(),
            )
            .on_hover_text("Click to filter Library • Right-click for actions");
        if lbl_resp.clicked() {
            *action = DashboardAction::OpenGenresInLibrary(vec![g.genre.clone()]);
        }
        lbl_resp.context_menu(|ui| {
            if ui.button("🎵 Filter in LIBRARY").clicked() {
                *action = DashboardAction::OpenGenresInLibrary(vec![g.genre.clone()]);
                ui.close_menu();
            }
            if !in_place {
                if let Some(ref out) = output_dir {
                    let folder = resolve_existing_genre_dir(out, &g.genre);
                    if ui.button("📁 Open Genre Folder").clicked() {
                        open_in_explorer(&folder);
                        ui.close_menu();
                    }
                }
            }
            if !g.genre.eq_ignore_ascii_case("DUPES") {
                if ui.button("▶ Analyze Genre in Re-genre Lab").clicked() {
                    *action = DashboardAction::OpenReGenreForGenre(g.genre.clone());
                    ui.close_menu();
                }
                if ui.button("🤖 Scan Genre in AI Detector").clicked() {
                    *action = DashboardAction::OpenAiDetectForGenre(g.genre.clone());
                    ui.close_menu();
                }
            }

            ui.separator();

            ui.menu_button("📂 Move to Family", |ui| {
                for fam in &family_names {
                    let is_cur = fam.eq_ignore_ascii_case(&current_fam);
                    let lbl = if is_cur {
                        format!("✓ {fam}")
                    } else {
                        fam.clone()
                    };
                    if ui.selectable_label(is_cur, lbl).clicked() {
                        config.set_genre_family_override(&g.genre, fam);
                        *config_changed = true;
                        ui.close_menu();
                    }
                }
                let is_other = current_fam.eq_ignore_ascii_case("Other");
                let other_lbl = if is_other {
                    "✓ Other"
                } else {
                    "Other"
                };
                if ui.selectable_label(is_other, other_lbl).clicked() {
                    config.set_genre_family_override(&g.genre, "Other");
                    *config_changed = true;
                    ui.close_menu();
                }
                if has_override {
                    ui.separator();
                    if ui.button("↺ Auto-Assign Family").clicked() {
                        config.clear_genre_family_override(&g.genre);
                        *config_changed = true;
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui
                    .button(RichText::new("➕ New Family & Move Here…").color(accent_emerald()))
                    .clicked()
                {
                    state.open_new_family_modal(Some(g.genre.clone()));
                    ui.close_menu();
                }
            });

            if !g.genre.eq_ignore_ascii_case("DUPES") {
                let similar = find_similar_genres_for(
                    &g.genre,
                    music_genres,
                    &config.ignored_similar_genre_pairs,
                );
                if !similar.is_empty() {
                    ui.menu_button(
                        RichText::new("⚡ Merge into Similar").color(accent_amber()),
                        |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Merge {} track(s) from \"{}\" into:",
                                    g.count, g.genre
                                ))
                                .size(11.5)
                                .color(text_muted()),
                            );
                            ui.separator();
                            for (target, tcount, kind, _score) in similar.into_iter().take(8) {
                                let badge = match kind {
                                    GenreSimilarityKind::PunctuationTwin => "Twin",
                                    GenreSimilarityKind::FuzzyMatch => "Similar",
                                };
                                let lbl = format!("{target} ({tcount}) - {badge}");
                                if ui.button(lbl).clicked() {
                                    outcome.merge_genres.push(MergeGenreRequest {
                                        source_genre: g.genre.clone(),
                                        target_genre: target,
                                        add_alias: true,
                                        write_tags: config.merge_genre_writes_tags,
                                    });
                                    ui.close_menu();
                                }
                            }
                        },
                    );
                }
                if ui
                    .button(
                        RichText::new(format!("🔀 Merge \"{}\" into Genre…", g.genre))
                            .color(accent_amber()),
                    )
                    .clicked()
                {
                    state.open_merge_genre_modal(
                        &g.genre,
                        g.count,
                        music_genres,
                        config.merge_genre_writes_tags,
                        &config.ignored_similar_genre_pairs,
                    );
                    ui.close_menu();
                }
            }
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !in_place {
                if let Some(ref out) = output_dir {
                    let folder = resolve_existing_genre_dir(out, &g.genre);
                    if ui_icon_button(
                        ui,
                        UiIcon::OpenFolder,
                        egui::Vec2::splat(20.0),
                        text_muted(),
                    )
                    .on_hover_text(format!("Open {}", folder.display()))
                    .clicked()
                    {
                        open_in_explorer(&folder);
                    }
                }
            }
            if has_override {
                ui.label(
                    RichText::new("★")
                        .size(11.0)
                        .color(accent_amber()),
                )
                .on_hover_text(format!("Manually assigned to family \"{current_fam}\""));
            }
            status_pill(
                ui,
                &format!("{} track{}", g.count, if g.count == 1 { "" } else { "s" }),
                accent_cyan(),
            );
        });
    });
}

fn render_family_manager_modal(
    ctx: &egui::Context,
    config: &mut AppConfig,
    music_genres: &[GenreCount],
    state: &mut DashboardViewState,
    config_changed: &mut bool,
) {
    if !state.family_manager_open {
        return;
    }

    if state.drafts_dirty_sync {
        state.family_name_drafts.clear();
        state.family_keywords_drafts.clear();
        for f in &config.genre_families {
            state
                .family_name_drafts
                .insert(f.name.clone(), f.name.clone());
            state
                .family_keywords_drafts
                .insert(f.name.clone(), f.keywords.join(", "));
        }
        state.drafts_dirty_sync = false;
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape))
        && !state.new_family_modal_open
        && state.rename_family_target.is_none()
    {
        state.family_manager_open = false;
        return;
    }

    let mut keep_open = true;
    let mut pending_move: Option<(String, isize)> = None;
    let mut pending_delete: Option<String> = None;
    let mut pending_rename: Option<(String, String)> = None;
    let mut pending_keywords: Option<(String, String)> = None;
    let mut pending_clear_override: Option<String> = None;

    egui::Window::new("Manage Genre Families")
        .collapsible(false)
        .resizable(true)
        .default_size([700.0, 500.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut keep_open)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(
                    "Top-level families are checked in priority order (top first). Separate keywords with commas; genres without a match go to Other.",
                )
                .size(12.0)
                .color(text_muted()),
            );
            ui.add_space(4.0);

            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(RichText::new("➕ Add New Family…").color(accent_emerald()))
                    .clicked()
                {
                    state.open_new_family_modal(None);
                }
                if ui.button("↺ Reset All to Defaults").clicked() {
                    config.reset_genre_families_to_defaults();
                    state.drafts_dirty_sync = true;
                    *config_changed = true;
                }
            });
            ui.add_space(6.0);

            let rules_len = config.genre_families.len();
            let rules_snapshot = config.genre_families.clone();

            ScrollArea::vertical()
                .id_salt("family_manager_scroll")
                .max_height(340.0)
                .show(ui, |ui| {
                    for (idx, rule) in rules_snapshot.iter().enumerate() {
                        let focused = state
                            .family_manager_focus
                            .as_deref()
                            .is_some_and(|f| f.eq_ignore_ascii_case(&rule.name));
                        let border_col = if focused {
                            accent_cyan()
                        } else {
                            border_subtle()
                        };

                        let matched_count = music_genres
                            .iter()
                            .filter(|gc| {
                                let norm = normalize_genre_key(&gc.genre);
                                config
                                    .genre_family_overrides
                                    .get(&norm)
                                    .is_some_and(|ov| ov.eq_ignore_ascii_case(&rule.name))
                                    || rule.keywords.iter().any(|k| genre_matches_keyword(&norm, k))
                            })
                            .count();

                        egui::Frame::none()
                            .fill(bg_elevated())
                            .stroke(Stroke::new(
                                if focused { 1.5_f32 } else { 1.0_f32 },
                                border_col,
                            ))
                            .rounding(Rounding::same(6.0))
                            .inner_margin(Margin::same(8.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_enabled_ui(idx > 0, |ui| {
                                        if ui.small_button("▲").on_hover_text("Higher priority").clicked() {
                                            pending_move = Some((rule.name.clone(), -1));
                                        }
                                    });
                                    ui.add_enabled_ui(idx + 1 < rules_len, |ui| {
                                        if ui.small_button("▼").on_hover_text("Lower priority").clicked() {
                                            pending_move = Some((rule.name.clone(), 1));
                                        }
                                    });

                                    let name_buf = state
                                        .family_name_drafts
                                        .entry(rule.name.clone())
                                        .or_insert_with(|| rule.name.clone());
                                    let name_resp = ui.add(
                                        egui::TextEdit::singleline(name_buf).desired_width(150.0),
                                    );
                                    let name_changed =
                                        !name_buf.trim().is_empty() && name_buf.trim() != rule.name;
                                    if name_changed
                                        && (name_resp.lost_focus()
                                            || ui.small_button("Rename").clicked())
                                    {
                                        pending_rename =
                                            Some((rule.name.clone(), name_buf.trim().to_string()));
                                    }

                                    status_pill(
                                        ui,
                                        &format!("{matched_count} genre(s)"),
                                        accent_cyan(),
                                    );

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui_icon_button(
                                                ui,
                                                UiIcon::Trash,
                                                egui::Vec2::splat(20.0),
                                                accent_red(),
                                            )
                                            .on_hover_text("Delete family")
                                            .clicked()
                                            {
                                                pending_delete = Some(rule.name.clone());
                                            }
                                        },
                                    );
                                });

                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Keywords:")
                                            .size(11.5)
                                            .color(text_muted()),
                                    );
                                    let kw_buf = state
                                        .family_keywords_drafts
                                        .entry(rule.name.clone())
                                        .or_insert_with(|| rule.keywords.join(", "));
                                    let kw_resp = ui.add(
                                        egui::TextEdit::singleline(kw_buf)
                                            .hint_text("comma-separated keywords…")
                                            .desired_width((ui.available_width() - 8.0).max(200.0)),
                                    );
                                    if kw_resp.changed() {
                                        pending_keywords =
                                            Some((rule.name.clone(), kw_buf.clone()));
                                    }
                                });
                            });
                        ui.add_space(4.0);
                    }

                    if !config.genre_family_overrides.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Manual Per-Genre Family Assignments")
                                .strong()
                                .size(12.5)
                                .color(text_primary()),
                        );
                        ui.separator();
                        for (k, v) in &config.genre_family_overrides {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(k).monospace().size(11.5).color(accent_cyan()));
                                ui.label("->");
                                ui.label(RichText::new(v).strong().size(11.5));
                                if ui
                                    .small_button(RichText::new("✕").color(accent_red()))
                                    .on_hover_text("Revert to automatic keyword matching")
                                    .clicked()
                                {
                                    pending_clear_override = Some(k.clone());
                                }
                            });
                        }
                    }
                });
        });

    if let Some((name, delta)) = pending_move {
        if config.move_genre_family(&name, delta) {
            *config_changed = true;
        }
    }
    if let Some((old_n, new_n)) = pending_rename {
        if config.rename_genre_family(&old_n, &new_n) {
            state.drafts_dirty_sync = true;
            *config_changed = true;
        }
    }
    if let Some((fam_name, kw_raw)) = pending_keywords {
        if let Some(rule) = config
            .genre_families
            .iter_mut()
            .find(|r| r.name.eq_ignore_ascii_case(&fam_name))
        {
            rule.keywords = kw_raw
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            *config_changed = true;
        }
    }
    if let Some(name) = pending_delete {
        if config.delete_genre_family(&name) {
            state.drafts_dirty_sync = true;
            *config_changed = true;
        }
    }
    if let Some(k) = pending_clear_override {
        config.genre_family_overrides.remove(&k);
        *config_changed = true;
    }

    if !keep_open {
        state.family_manager_open = false;
        state.family_manager_focus = None;
    }
}

fn render_rename_family_modal(
    ctx: &egui::Context,
    config: &mut AppConfig,
    state: &mut DashboardViewState,
    config_changed: &mut bool,
) {
    let Some(old_name) = state.rename_family_target.clone() else {
        return;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.rename_family_target = None;
        return;
    }

    let mut close_modal = false;
    egui::Window::new(format!("Rename Family \"{old_name}\""))
        .collapsible(false)
        .resizable(false)
        .fixed_size([360.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label("New family name:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.rename_family_input).desired_width(330.0),
            );
            if state.rename_family_just_opened {
                resp.request_focus();
                state.rename_family_just_opened = false;
            }
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let trimmed = state.rename_family_input.trim().to_string();
            let valid = !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("Other")
                && !trimmed.eq_ignore_ascii_case("Special / Holding");

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let save_clicked = ui
                    .add_enabled(valid, egui::Button::new("Save"))
                    .clicked();
                if valid && (save_clicked || enter) {
                    if config.rename_genre_family(&old_name, &trimmed) {
                        state.drafts_dirty_sync = true;
                        *config_changed = true;
                    }
                    close_modal = true;
                }
                if ui.button("Cancel").clicked() {
                    close_modal = true;
                }
            });
        });

    if close_modal {
        state.rename_family_target = None;
    }
}

fn render_new_family_modal(
    ctx: &egui::Context,
    config: &mut AppConfig,
    state: &mut DashboardViewState,
    config_changed: &mut bool,
) {
    if !state.new_family_modal_open {
        return;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.new_family_modal_open = false;
        state.new_family_assign_genre = None;
        return;
    }

    let mut close_modal = false;
    egui::Window::new("Create New Genre Family")
        .collapsible(false)
        .resizable(false)
        .fixed_size([400.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            if let Some(ref g) = state.new_family_assign_genre {
                ui.label(
                    RichText::new(format!("Will also move \"{g}\" into this new family."))
                        .size(12.0)
                        .color(accent_cyan()),
                );
                ui.add_space(4.0);
            }
            ui.label("Family name:");
            let name_resp = ui.add(
                egui::TextEdit::singleline(&mut state.new_family_name)
                    .hint_text("e.g. Afro & Latin")
                    .desired_width(370.0),
            );
            if state.new_family_just_opened {
                name_resp.request_focus();
                state.new_family_just_opened = false;
            }
            ui.add_space(4.0);
            ui.label("Auto-match keywords (comma-separated, optional):");
            let kw_resp = ui.add(
                egui::TextEdit::singleline(&mut state.new_family_keywords)
                    .hint_text("e.g. afro, latin, baile, kuduro")
                    .desired_width(370.0),
            );

            let enter = (name_resp.lost_focus() || kw_resp.lost_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let trimmed = state.new_family_name.trim().to_string();
            let valid = !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("Other")
                && !trimmed.eq_ignore_ascii_case("Special / Holding")
                && !config
                    .genre_families
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(&trimmed));

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let clicked = ui
                    .add_enabled(valid, egui::Button::new("Create Family"))
                    .clicked();
                if valid && (clicked || enter) {
                    let kws: Vec<String> = state
                        .new_family_keywords
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if config.add_genre_family(&trimmed, kws) {
                        if let Some(ref genre) = state.new_family_assign_genre {
                            config.set_genre_family_override(genre, &trimmed);
                        }
                        state.drafts_dirty_sync = true;
                        *config_changed = true;
                    }
                    close_modal = true;
                }
                if ui.button("Cancel").clicked() {
                    close_modal = true;
                }
            });
        });

    if close_modal {
        state.new_family_modal_open = false;
        state.new_family_assign_genre = None;
    }
}

fn render_merge_genre_modal(
    ctx: &egui::Context,
    music_genres: &[GenreCount],
    in_place: bool,
    state: &mut DashboardViewState,
) -> Option<MergeGenreRequest> {
    let (source_genre, track_count) = state.merge_genre_source.clone()?;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.merge_genre_source = None;
        return None;
    }

    let q = state.merge_genre_target_input.trim().to_ascii_lowercase();
    let mut candidates: Vec<&GenreCount> = music_genres
        .iter()
        .filter(|g| !g.genre.eq_ignore_ascii_case(&source_genre))
        .filter(|g| q.is_empty() || g.genre.to_ascii_lowercase().contains(&q))
        .collect();
    candidates.sort_by(|a, b| {
        let sa = classify_genre_similarity(&source_genre, &a.genre);
        let sb = classify_genre_similarity(&source_genre, &b.genre);
        let rank_a = match sa {
            Some((GenreSimilarityKind::PunctuationTwin, _)) => 2u8,
            Some((GenreSimilarityKind::FuzzyMatch, _)) => 1u8,
            None => 0u8,
        };
        let rank_b = match sb {
            Some((GenreSimilarityKind::PunctuationTwin, _)) => 2u8,
            Some((GenreSimilarityKind::FuzzyMatch, _)) => 1u8,
            None => 0u8,
        };
        rank_b
            .cmp(&rank_a)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.genre.cmp(&b.genre))
    });

    let mut result: Option<MergeGenreRequest> = None;
    let mut close_modal = false;

    egui::Window::new(format!("Merge Genre \"{source_genre}\""))
        .collapsible(false)
        .resizable(false)
        .fixed_size([460.0, 0.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!(
                    "Merge all {track_count} track(s) from \"{source_genre}\" into:"
                ))
                .strong()
                .color(text_primary()),
            );
            ui.label(
                RichText::new(if in_place {
                    "Updates track genre assignments in the database (files stay in place)."
                } else {
                    "Moves files into the target genre folder and removes the empty source folder automatically."
                })
                .size(11.5)
                .color(text_muted()),
            );
            ui.add_space(6.0);

            let input_resp = ui.add(
                egui::TextEdit::singleline(&mut state.merge_genre_target_input)
                    .hint_text("Type or pick target genre…")
                    .desired_width(430.0),
            );
            if state.merge_genre_just_opened {
                input_resp.request_focus();
                state.merge_genre_just_opened = false;
            }

            ui.add_space(4.0);
            egui::Frame::none()
                .fill(bg_elevated())
                .stroke(Stroke::new(1.0_f32, border_subtle()))
                .rounding(Rounding::same(6.0))
                .inner_margin(Margin::same(6.0))
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("merge_genre_candidates_scroll")
                        .max_height(175.0)
                        .show(ui, |ui| {
                            if candidates.is_empty() {
                                ui.label(
                                    RichText::new("No matching existing genres; will create new target genre")
                                        .size(11.5)
                                        .color(text_muted()),
                                );
                            } else {
                                for cand in &candidates {
                                    let is_selected = state
                                        .merge_genre_target_input
                                        .trim()
                                        .eq_ignore_ascii_case(&cand.genre);
                                    let badge = match classify_genre_similarity(&source_genre, &cand.genre) {
                                        Some((GenreSimilarityKind::PunctuationTwin, _)) => format!(
                                            "{} ({} tracks) - Punctuation Twin",
                                            cand.genre, cand.count
                                        ),
                                        Some((GenreSimilarityKind::FuzzyMatch, _)) => format!(
                                            "{} ({} tracks) - Similar",
                                            cand.genre, cand.count
                                        ),
                                        None => format!("{} ({} tracks)", cand.genre, cand.count),
                                    };
                                    if ui.selectable_label(is_selected, badge).clicked() {
                                        state.merge_genre_target_input = cand.genre.clone();
                                    }
                                }
                            }
                        });
                });

            ui.add_space(6.0);
            ui.checkbox(
                &mut state.merge_genre_write_tags,
                "Update embedded audio GENRE tag on moved tracks",
            );
            ui.checkbox(
                &mut state.merge_genre_add_alias,
                format!(
                    "Also add Genre Alias rule (\"{}\" -> target) for future downloads",
                    source_genre.to_lowercase()
                ),
            );

            ui.add_space(8.0);
            let target = state.merge_genre_target_input.trim().to_string();
            let valid = !target.is_empty() && !target.eq_ignore_ascii_case(&source_genre);
            let enter = input_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            ui.horizontal(|ui| {
                let merge_btn = ui
                    .add_enabled(
                        valid,
                        egui::Button::new(
                            RichText::new(format!("🔀 Merge {track_count} Track(s)"))
                                .strong()
                                .color(text_on_accent()),
                        )
                        .fill(accent_amber()),
                    )
                    .clicked();
                if valid && (merge_btn || enter) {
                    result = Some(MergeGenreRequest {
                        source_genre: source_genre.clone(),
                        target_genre: target,
                        add_alias: state.merge_genre_add_alias,
                        write_tags: state.merge_genre_write_tags,
                    });
                    close_modal = true;
                }
                if ui.button("Cancel").clicked() {
                    close_modal = true;
                }
            });
        });

    if close_modal {
        state.merge_genre_source = None;
    }
    result
}

fn render_inline_merge_progress(ui: &mut Ui, task: &TaskProgress) {
    egui::Frame::none()
        .fill(bg_elevated())
        .stroke(Stroke::new(1.0_f32, accent_cyan()))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::same(8.0))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(&task.detail)
                        .strong()
                        .size(12.5)
                        .color(accent_cyan()),
                );
                if task.total > 0 {
                    ui.label(
                        RichText::new(format!("({}/{})", task.completed, task.total))
                            .size(12.0)
                            .color(text_muted()),
                    );
                }
                if !task.current_item.is_empty() {
                    ui.label(
                        RichText::new(format!("- {}", task.current_item))
                            .size(11.5)
                            .color(text_muted()),
                    );
                }
            });
            ui.add_space(4.0);
            if task.total > 0 {
                let frac = task.fraction();
                ui.add(
                    ProgressBar::new(frac)
                        .fill(accent_cyan())
                        .text(format!("{:.0}% ({}/{})", frac * 100.0, task.completed, task.total))
                        .desired_height(13.0),
                );
            } else {
                ui.add(
                    ProgressBar::new(0.0)
                        .text("Preparing merge...")
                        .desired_height(13.0),
                );
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn render_similar_genres_modal(
    ctx: &egui::Context,
    config: &mut AppConfig,
    similar_pairs: &[SimilarGenrePair],
    merge_task: Option<&TaskProgress>,
    in_place: bool,
    state: &mut DashboardViewState,
    outcome: &mut DashboardOutcome,
    config_changed: &mut bool,
) {
    if !state.similar_genres_modal_open {
        return;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.similar_genres_modal_open = false;
        return;
    }

    let mut close_modal = false;
    let twin_count = similar_pairs
        .iter()
        .filter(|p| p.kind == GenreSimilarityKind::PunctuationTwin)
        .count();

    egui::Window::new("Similar & Duplicate Genre Folders")
        .collapsible(false)
        .resizable(true)
        .default_size([640.0, 420.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(
                RichText::new(if in_place {
                    "Detected genre tags that look like duplicates or close variants. Merging updates track genre metadata and adds an alias rule."
                } else {
                    "Detected genre folders in MUSIC\\ that look like duplicates or close variants. Merging moves tracks into the target folder, removes the empty source folder, and saves an alias rule."
                })
                .size(12.0)
                .color(text_muted()),
            );
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                if twin_count > 0
                    && ui
                        .button(
                            RichText::new(format!("🔀 Merge All {twin_count} Exact Twin(s)"))
                                .strong()
                                .color(text_on_accent()),
                        )
                        .on_hover_text(
                            "One-click cleanup for punctuation/spacing twins (e.g. 'Techno (Raw . Deep / Hypnotic' -> 'Techno (Raw Deep Hypnotic')",
                        )
                        .clicked()
                {
                    let mut used_sources: HashSet<String> = HashSet::new();
                    let mut used_targets: HashSet<String> = HashSet::new();
                    for pair in similar_pairs
                        .iter()
                        .filter(|p| p.kind == GenreSimilarityKind::PunctuationTwin)
                    {
                        let key = genre_pair_key(&pair.source_genre, &pair.target_genre);
                        let (src, dst) = if state.similar_pair_swapped.contains(&key) {
                            (&pair.target_genre, &pair.source_genre)
                        } else {
                            (&pair.source_genre, &pair.target_genre)
                        };
                        let sl = src.to_lowercase();
                        let dl = dst.to_lowercase();
                        if used_sources.contains(&sl)
                            || used_sources.contains(&dl)
                            || used_targets.contains(&sl)
                        {
                            continue;
                        }
                        used_sources.insert(sl);
                        used_targets.insert(dl);
                        outcome.merge_genres.push(MergeGenreRequest {
                            source_genre: src.clone(),
                            target_genre: dst.clone(),
                            add_alias: true,
                            write_tags: config.merge_genre_writes_tags,
                        });
                    }
                }
                if !in_place
                    && ui
                        .button("🧹 Clean Empty Folders")
                        .on_hover_text(
                            "Remove any already-empty folders inside MUSIC\\ (only empty or Windows Thumbs.db/desktop.ini)",
                        )
                        .clicked()
                {
                    outcome.cleanup_empty_folders = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close_modal = true;
                    }
                });
            });

            ui.add_space(6.0);
            if let Some(task) = merge_task {
                render_inline_merge_progress(ui, task);
                ui.add_space(6.0);
            }
            ui.separator();

            if similar_pairs.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("All clear! No similar or duplicate genre folders detected.")
                        .strong()
                        .color(accent_emerald()),
                );
            } else {
                ScrollArea::vertical()
                    .id_salt("similar_genres_modal_scroll")
                    .max_height(310.0)
                    .show(ui, |ui| {
                        for pair in similar_pairs {
                            let key = genre_pair_key(&pair.source_genre, &pair.target_genre);
                            let swapped = state.similar_pair_swapped.contains(&key);
                            let (src_name, src_count, dst_name, dst_count) = if swapped {
                                (
                                    &pair.target_genre,
                                    pair.target_count,
                                    &pair.source_genre,
                                    pair.source_count,
                                )
                            } else {
                                (
                                    &pair.source_genre,
                                    pair.source_count,
                                    &pair.target_genre,
                                    pair.target_count,
                                )
                            };

                            egui::Frame::none()
                                .fill(bg_elevated())
                                .stroke(Stroke::new(1.0_f32, border_subtle()))
                                .rounding(Rounding::same(6.0))
                                .inner_margin(Margin::same(8.0))
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        match pair.kind {
                                            GenreSimilarityKind::PunctuationTwin => {
                                                status_pill(ui, "Twin", accent_amber());
                                            }
                                            GenreSimilarityKind::FuzzyMatch => {
                                                status_pill(
                                                    ui,
                                                    &format!(
                                                        "Similar {:.0}%",
                                                        pair.score * 100.0
                                                    ),
                                                    accent_cyan(),
                                                );
                                            }
                                        }
                                        ui.label(
                                            RichText::new(format!("{src_name} ({src_count})"))
                                                .strong()
                                                .color(text_primary()),
                                        );
                                        ui.label(RichText::new("->").color(text_muted()));
                                        ui.label(
                                            RichText::new(format!("{dst_name} ({dst_count})"))
                                                .strong()
                                                .color(accent_emerald()),
                                        );
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .small_button(
                                                RichText::new("🔀 Merge + Save Alias")
                                                    .strong()
                                                    .color(accent_amber()),
                                            )
                                            .clicked()
                                        {
                                            outcome.merge_genres.push(MergeGenreRequest {
                                                source_genre: src_name.clone(),
                                                target_genre: dst_name.clone(),
                                                add_alias: true,
                                                write_tags: config.merge_genre_writes_tags,
                                            });
                                        }
                                        if ui
                                            .small_button("⇄ Swap")
                                            .on_hover_text("Reverse which genre folder stays and which gets merged away")
                                            .clicked()
                                        {
                                            if swapped {
                                                state.similar_pair_swapped.remove(&key);
                                            } else {
                                                state.similar_pair_swapped.insert(key.clone());
                                            }
                                        }
                                        if ui
                                            .small_button("Keep Separate")
                                            .on_hover_text(
                                                "Remember that these two genres are intentionally different",
                                            )
                                            .clicked()
                                            && config.ignore_similar_genre_pair(
                                                &pair.source_genre,
                                                &pair.target_genre,
                                            )
                                        {
                                            *config_changed = true;
                                        }
                                    });
                                });
                            ui.add_space(4.0);
                        }
                    });
            }
        });

    if close_modal {
        state.similar_genres_modal_open = false;
    }
}

pub fn open_in_explorer(path: &Path) {
    #[cfg(windows)]
    {
        let _ = Command::new("explorer").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}
