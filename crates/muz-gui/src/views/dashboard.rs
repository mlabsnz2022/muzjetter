use std::path::Path;
use std::process::Command;

use egui::{Color32, RichText, ScrollArea, Ui};
use muz_core::{
    is_utility_bucket_name, resolve_existing_genre_dir, ActivityRecord, AppConfig, DashboardStats,
    EngineCommand, EngineHandle, GenreCount, TrackFilter, MUSIC_ROOT_FOLDER,
};

use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_purple, accent_red, bg_elevated,
    border_subtle, card_frame, format_bytes, list_text_secondary_size, list_text_size,
    prominent_search_bar, responsive_split_bar, status_pill, text_muted, text_on_accent,
    text_primary,
};
use crate::views::genre_ui::group_genres_by_family;

pub enum DashboardAction {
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

#[allow(clippy::too_many_arguments)]
pub fn render_dashboard(
    ui: &mut Ui,
    config: &AppConfig,
    stats: &DashboardStats,
    genres: &[GenreCount],
    legacy_root_genre_count: usize,
    errored_zip_count: usize,
    regene_pending_count: usize,
    activity: &[ActivityRecord],
    activity_filter: &mut String,
    focus_activity_search_requested: &mut bool,
    engine: &EngineHandle,
) -> DashboardAction {
    let mut action = DashboardAction::None;
    let in_place = config.is_in_place_mode();

    // Setup callout if folders aren't picked yet
    if in_place && config.output_dir.is_none() {
        card_frame().show(ui, |ui| {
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
        card_frame().show(ui, |ui| {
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
        card_frame().show(ui, |ui| {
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

    // Split main dashboard into Genre Breakdown & Activity Feed (stacks cleanly when narrow)
    if ui.available_width() >= 760.0 {
        ui.columns(2, |cols| {
            render_genre_breakdown_card(
                &mut cols[0],
                config,
                &music_genres,
                legacy_root_genre_count,
                in_place,
                &mut action,
            );
            render_activity_log_card(
                &mut cols[1],
                activity,
                activity_filter,
                focus_activity_search_requested,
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
            legacy_root_genre_count,
            in_place,
            &mut action,
        );
        ui.add_space(8.0);
        render_activity_log_card(
            ui,
            activity,
            activity_filter,
            focus_activity_search_requested,
            in_place,
            engine,
            &mut action,
        );
    }

    action
}

fn render_genre_breakdown_card(
    ui: &mut Ui,
    config: &AppConfig,
    music_genres: &[GenreCount],
    legacy_root_genre_count: usize,
    in_place: bool,
    action: &mut DashboardAction,
) {
    card_frame().show(ui, |ui| {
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
                    RichText::new("🌳 Families").strong().color(text_on_accent())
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

        if music_genres.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("No sorted genre folders yet. Run a scan to organize your tracks.")
                    .color(text_muted()),
            );
        } else {
            ScrollArea::vertical()
                .id_salt("dashboard_genres_scroll")
                .max_height(380.0)
                .show(ui, |ui| {
                    if config.group_genres_by_family {
                        let families = group_genres_by_family(music_genres);
                        let default_open = families.len() <= 4;
                        for (family_name, total_tracks, items) in families {
                            let all_subgenres: Vec<String> =
                                items.iter().map(|i| i.genre.clone()).collect();
                            egui::CollapsingHeader::new(
                                RichText::new(format!(
                                    "{family_name} ({total_tracks} track{} across {})",
                                    if total_tracks == 1 { "" } else { "s" },
                                    items.len()
                                ))
                                .strong()
                                .color(accent_cyan()),
                            )
                            .id_salt(("genre_family", family_name))
                            .default_open(default_open)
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
                                        config.output_dir.as_deref(),
                                        in_place,
                                        action,
                                    );
                                }
                            });
                        }
                    } else {
                        for g in music_genres {
                            render_genre_row(
                                ui,
                                g,
                                config.output_dir.as_deref(),
                                in_place,
                                action,
                            );
                        }
                    }
                });
        }
    });
}

fn render_activity_log_card(
    ui: &mut Ui,
    activity: &[ActivityRecord],
    activity_filter: &mut String,
    focus_activity_search_requested: &mut bool,
    in_place: bool,
    engine: &EngineHandle,
    action: &mut DashboardAction,
) {
    card_frame().show(ui, |ui| {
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
        ScrollArea::vertical()
            .id_salt("dashboard_activity_scroll")
            .max_height(350.0)
            .show(ui, |ui| {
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
    let resp = card_frame()
        .show(ui, |ui| {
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

fn render_genre_row(
    ui: &mut Ui,
    g: &GenreCount,
    output_dir: Option<&Path>,
    in_place: bool,
    action: &mut DashboardAction,
) {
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
                if let Some(out) = output_dir {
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
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !in_place {
                if let Some(out) = output_dir {
                    let folder = resolve_existing_genre_dir(out, &g.genre);
                    if ui
                        .small_button("📁")
                        .on_hover_text(format!("Open {}", folder.display()))
                        .clicked()
                    {
                        open_in_explorer(&folder);
                    }
                }
            }
            status_pill(
                ui,
                &format!("{} track{}", g.count, if g.count == 1 { "" } else { "s" }),
                accent_cyan(),
            );
        });
    });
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
