use std::path::Path;
use std::process::Command;

use egui::{Color32, RichText, ScrollArea, Ui};
use muz_core::{
    is_utility_bucket_name, resolve_existing_genre_dir, ActivityRecord, AppConfig, DashboardStats,
    EngineCommand, EngineHandle, GenreCount, TrackFilter, MUSIC_ROOT_FOLDER,
};

use crate::theme::{
    card_frame, format_bytes, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD,
    ACCENT_PURPLE, ACCENT_RED, BG_ELEVATED, BORDER_SUBTLE, TEXT_MUTED, TEXT_ON_ACCENT,
    TEXT_PRIMARY,
};
use crate::views::genre_ui::group_genres_by_family;

pub enum DashboardAction {
    None,
    OpenGenresInLibrary(Vec<String>),
    OpenLibraryFilter(TrackFilter),
    OpenZipCleanup,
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
    activity: &[ActivityRecord],
    activity_filter: &mut String,
    engine: &EngineHandle,
) -> DashboardAction {
    let mut action = DashboardAction::None;

    // Setup callout if folders aren't picked yet
    if config.watch_dir.is_none() || config.output_dir.is_none() {
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Welcome to MuzJetter")
                    .size(16.0)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.label(
                RichText::new(
                    "Select a Watch Folder (your music downloads) and an Output Folder in the top bar, then click Scan Now or enable Auto-Watch.",
                )
                .color(TEXT_MUTED),
            );
        });
        ui.add_space(8.0);
    }

    // KPI Summary Cards
    ui.columns(5, |cols| {
        kpi_card(
            &mut cols[0],
            "Sorted Tracks",
            &stats.sorted_tracks.to_string(),
            ACCENT_EMERALD,
            || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
        );
        kpi_card(
            &mut cols[1],
            "Genres Found",
            &stats.distinct_genres.to_string(),
            ACCENT_CYAN,
            || action = DashboardAction::OpenLibraryFilter(TrackFilter::Sorted),
        );
        kpi_card(
            &mut cols[2],
            "UNKNOWN",
            &stats.unknown_tracks.to_string(),
            ACCENT_AMBER,
            || action = DashboardAction::OpenLibraryFilter(TrackFilter::Unknown),
        );
        kpi_card(
            &mut cols[3],
            "DUPES",
            &stats.dupe_tracks.to_string(),
            ACCENT_PURPLE,
            || action = DashboardAction::OpenLibraryFilter(TrackFilter::Dupe),
        );
        kpi_card(
            &mut cols[4],
            "Pending ZIPs",
            &format!(
                "{} ({})",
                stats.pending_zips_count,
                format_bytes(stats.pending_zips_bytes)
            ),
            if stats.pending_zips_count > 0 {
                ACCENT_AMBER
            } else {
                TEXT_MUTED
            },
            || action = DashboardAction::OpenZipCleanup,
        );
    });

    ui.add_space(10.0);

    // Quick-access bar separating Utility Folders from Genre Folders
    if let Some(ref out) = config.output_dir {
        card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Output Buckets:")
                        .size(12.5)
                        .strong()
                        .color(TEXT_MUTED),
                );
                let music_dir = out.join(MUSIC_ROOT_FOLDER);
                if ui
                    .add_enabled(
                        music_dir.exists(),
                        egui::Button::new(RichText::new("📁 MUSIC").strong().color(ACCENT_CYAN))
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
                        ACCENT_RED
                    } else if bucket == "UNKNOWN" && stats.unknown_tracks > 0 {
                        ACCENT_AMBER
                    } else if bucket == "DUPES" && stats.dupe_tracks > 0 {
                        ACCENT_PURPLE
                    } else {
                        TEXT_PRIMARY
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

    let music_genres: Vec<GenreCount> = genres
        .iter()
        .filter(|g| !is_utility_bucket_name(&g.genre))
        .cloned()
        .collect();

    // Split main dashboard into Genre Folders (left) & Activity Feed (right)
    ui.columns(2, |cols| {
        // Left: Genre Folders Breakdown
        card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Genre Folders (MUSIC)")
                        .size(15.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(ref out) = config.output_dir {
                        let music_dir = out.join(MUSIC_ROOT_FOLDER);
                        let target = if music_dir.exists() {
                            &music_dir
                        } else {
                            out.as_path()
                        };
                        if ui.small_button("Open MUSIC Folder").clicked() {
                            open_in_explorer(target);
                        }
                    }
                    let fam_on = config.group_genres_by_family;
                    let fam_btn = egui::Button::new(if fam_on {
                        RichText::new("🌳 Families").strong().color(TEXT_ON_ACCENT)
                    } else {
                        RichText::new("🌳 Families").color(TEXT_MUTED)
                    })
                    .fill(if fam_on { ACCENT_CYAN } else { BG_ELEVATED })
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if fam_on { ACCENT_CYAN } else { BORDER_SUBTLE },
                    ));
                    if ui
                        .add(fam_btn)
                        .on_hover_text(
                            "Virtual UI grouping by Genre Family (keeps flat genre folders untouched inside MUSIC\\)",
                        )
                        .clicked()
                    {
                        action = DashboardAction::ToggleGroupByFamily;
                    }
                });
            });

            if legacy_root_genre_count > 0 {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{legacy_root_genre_count} older root genre folder(s) outside MUSIC\\"
                        ))
                        .size(11.5)
                        .color(ACCENT_AMBER),
                    );
                    if ui
                        .small_button(
                            RichText::new("📁 Tidy into MUSIC\\")
                                .strong()
                                .color(ACCENT_EMERALD),
                        )
                        .on_hover_text(
                            "Move existing root genre folders into MUSIC\\ while keeping APPS/DUPES/ERRORED/LOOPS/SAMPLEPACKS/SETS/UNKNOWN separated at top level",
                        )
                        .clicked()
                    {
                        action = DashboardAction::TidyOutputFolders;
                    }
                });
            }
            ui.separator();

            if music_genres.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("No sorted genre folders yet. Run a scan to organize your tracks.")
                        .color(TEXT_MUTED),
                );
            } else {
                ScrollArea::vertical()
                    .id_salt("dashboard_genres_scroll")
                    .max_height(380.0)
                    .show(ui, |ui| {
                        if config.group_genres_by_family {
                            let families = group_genres_by_family(&music_genres);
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
                                    .color(ACCENT_CYAN),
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
                                        action = DashboardAction::OpenGenresInLibrary(
                                            all_subgenres.clone(),
                                        );
                                    }
                                    for g in &items {
                                        render_genre_row(
                                            ui,
                                            g,
                                            config.output_dir.as_deref(),
                                            &mut action,
                                        );
                                    }
                                });
                            }
                        } else {
                            for g in &music_genres {
                                render_genre_row(
                                    ui,
                                    g,
                                    config.output_dir.as_deref(),
                                    &mut action,
                                );
                            }
                        }
                    });
            }
        });

        // Right: Live Activity Feed + Undo + Clear Log
        card_frame().show(&mut cols[1], |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Activity Log")
                        .size(15.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!activity.is_empty(), |ui| {
                        if ui
                            .button(RichText::new("Clear Log").color(ACCENT_AMBER))
                            .on_hover_text(
                                "Clear activity log entries (does not affect tracks or Undo Last Batch)",
                            )
                            .clicked()
                        {
                            action = DashboardAction::ClearActivityLog;
                        }
                    });
                    if ui
                        .button("Undo Last Batch")
                        .on_hover_text("Restore loose audio files moved in the most recent batch")
                        .clicked()
                    {
                        engine.send(EngineCommand::UndoLastBatch);
                    }
                });
            });

            ui.horizontal(|ui| {
                ui.label(RichText::new("Filter:").size(12.0).color(TEXT_MUTED));
                ui.add(
                    egui::TextEdit::singleline(activity_filter)
                        .hint_text("Search activity…")
                        .desired_width(220.0),
                );
                if !activity_filter.is_empty() && ui.small_button("✕").clicked() {
                    activity_filter.clear();
                }
            });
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
                            "error" => ACCENT_RED,
                            "warn" => ACCENT_AMBER,
                            _ => ACCENT_EMERALD,
                        };
                        let short_ts = item
                            .timestamp
                            .get(11..19)
                            .unwrap_or(&item.timestamp);

                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(short_ts)
                                    .monospace()
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                            ui.label(
                                RichText::new(format!("[{}]", item.action))
                                    .size(11.0)
                                    .strong()
                                    .color(color),
                            );
                            ui.label(RichText::new(&item.message).size(12.0));
                        });
                    }
                    if shown == 0 {
                        ui.label(RichText::new("No matching activity entries.").color(TEXT_MUTED));
                    }
                });
        });
    });

    action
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
            ui.label(RichText::new(title).size(11.5).color(TEXT_MUTED));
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
    action: &mut DashboardAction,
) {
    ui.horizontal(|ui| {
        let lbl_resp = ui
            .selectable_label(false, RichText::new(&g.genre).strong())
            .on_hover_text("Click to filter Library • Right-click for actions");
        if lbl_resp.clicked() {
            *action = DashboardAction::OpenGenresInLibrary(vec![g.genre.clone()]);
        }
        lbl_resp.context_menu(|ui| {
            if ui.button("🎵 Filter in LIBRARY").clicked() {
                *action = DashboardAction::OpenGenresInLibrary(vec![g.genre.clone()]);
                ui.close_menu();
            }
            if let Some(out) = output_dir {
                let folder = resolve_existing_genre_dir(out, &g.genre);
                if ui.button("📁 Open Genre Folder").clicked() {
                    open_in_explorer(&folder);
                    ui.close_menu();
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
            status_pill(
                ui,
                &format!("{} track{}", g.count, if g.count == 1 { "" } else { "s" }),
                ACCENT_CYAN,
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
