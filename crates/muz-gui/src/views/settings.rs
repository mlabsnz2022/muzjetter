use egui::{Margin, RichText, Rounding, ScrollArea, Stroke, Ui};
use muz_core::{
    config::default_genre_aliases, AmbiguousZipPolicy, AppConfig, AppTheme, ButtonAccentPreset,
    DedupeMode, DuplicateGenreImportPolicy, EngineCommand, EngineHandle, OutputSwitchBehavior,
    CURRENT_APP_VERSION,
};

use crate::audio::AudioPlayer;
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_red, bg_elevated, border_subtle,
    full_width_card, palette_for, prominent_search_bar, resolve_button_accent,
    responsive_split_bar, status_pill, styled_tab_button, text_muted, text_on_primary_accent,
    text_primary, toolbar_wrapped,
};
use crate::views::help::{open_online_manual, open_pdf_manual, TourTrack};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    AppearanceUi,
    AudioPlayback,
    ScanningFiles,
    GenresLibrary,
    MaintenanceHelp,
}

impl SettingsTab {
    pub const ALL: &'static [Self] = &[
        Self::AppearanceUi,
        Self::AudioPlayback,
        Self::ScanningFiles,
        Self::GenresLibrary,
        Self::MaintenanceHelp,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AppearanceUi => "Appearance & UI",
            Self::AudioPlayback => "Audio & Playback",
            Self::ScanningFiles => "Scanning & Files",
            Self::GenresLibrary => "Genres & Library",
            Self::MaintenanceHelp => "Maintenance & Help",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSectionId {
    Theme,
    InterfaceDisplay,
    LibraryDisplay,
    AudioPlayback,
    ScanningSafety,
    DedupeZip,
    DiskThresholds,
    OutputLibraries,
    GenreMerging,
    GenreAliases,
    DbMaintenance,
    ScanHistory,
    UpdatesModels,
    HelpTours,
}

pub struct SettingsSectionMeta {
    pub id: SettingsSectionId,
    pub tab: SettingsTab,
    pub title: &'static str,
    pub keywords: &'static str,
}

pub const SETTINGS_SECTIONS: &[SettingsSectionMeta] = &[
    SettingsSectionMeta {
        id: SettingsSectionId::Theme,
        tab: SettingsTab::AppearanceUi,
        title: "Appearance & Color Theme",
        keywords: "theme color palette dark light midnight slate daytime paper catppuccin nord tokyo booth button border accent custom teal cyan swatch reset",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::InterfaceDisplay,
        tab: SettingsTab::AppearanceUi,
        title: "Interface & Display",
        keywords: "tooltips hover navigation tabs left center alignment list text size font scale",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::LibraryDisplay,
        tab: SettingsTab::AppearanceUi,
        title: "Library Display",
        keywords: "hide loops folder filter library display",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::AudioPlayback,
        tab: SettingsTab::AudioPlayback,
        title: "Audio Playback",
        keywords: "audio device output volume mute needle drop percent jump autoplay auto-play continuous next track re-genre approve override keep advance delete",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::ScanningSafety,
        tab: SettingsTab::ScanningFiles,
        title: "Scanning & Download Safety",
        keywords: "auto-watch filesystem watcher catchup startup interval sweep settle delay scan mode packs apps copy move safety agreement warnings",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::DedupeZip,
        tab: SettingsTab::ScanningFiles,
        title: "Duplicate Detection & ZIP Cleanup",
        keywords: "duplicate dedupe blake3 size recycle bin zip ambiguous archive sample pack keywords",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::DiskThresholds,
        tab: SettingsTab::ScanningFiles,
        title: "Disk Space Thresholds",
        keywords: "disk space threshold warning critical pause gb free",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::OutputLibraries,
        tab: SettingsTab::GenresLibrary,
        title: "Output Libraries & Destination Switching",
        keywords: "output library destination switch profile database folder watch tidy legacy music",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::GenreMerging,
        tab: SettingsTab::GenresLibrary,
        title: "Genre Folder Merging & Duplicate Prevention",
        keywords: "merge genre folder duplicate twin fuzzy similar import embedded id3 tag keep separate",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::GenreAliases,
        tab: SettingsTab::GenresLibrary,
        title: "Genre Alias Rules",
        keywords: "genre alias rule shorthand mapping beatport dnb hip-hop reset",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::DbMaintenance,
        tab: SettingsTab::MaintenanceHelp,
        title: "Library Database Maintenance",
        keywords: "database sqlite rescan sync prune missing files",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::ScanHistory,
        tab: SettingsTab::MaintenanceHelp,
        title: "Source Folder Scan History",
        keywords: "scan history tracked items watch folder reset",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::UpdatesModels,
        tab: SettingsTab::MaintenanceHelp,
        title: "App Updates & Offline AI Models",
        keywords: "update github release version offline onnx ai detector discogs effnet fakeprint model download",
    },
    SettingsSectionMeta {
        id: SettingsSectionId::HelpTours,
        tab: SettingsTab::MaintenanceHelp,
        title: "Interactive Tours, Context Help & User Manual",
        keywords: "tour onboarding spotlight context help f1 pdf online manual",
    },
];

pub fn matching_settings_sections(query: &str) -> Vec<SettingsSectionId> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return SETTINGS_SECTIONS.iter().map(|s| s.id).collect();
    }
    SETTINGS_SECTIONS
        .iter()
        .filter(|sec| {
            let haystack = format!(
                "{} {} {}",
                sec.title.to_ascii_lowercase(),
                sec.tab.label().to_ascii_lowercase(),
                sec.keywords
            );
            tokens.iter().all(|tok| haystack.contains(tok))
        })
        .map(|s| s.id)
        .collect()
}

#[derive(Default)]
pub struct SettingsViewState {
    pub active_tab: SettingsTab,
    pub search: String,
    pub focus_search_requested: bool,
    pub new_alias_key: String,
    pub new_alias_target: String,
    pub custom_pack_keywords_draft: String,
    pub custom_pack_keywords_synced: bool,
    pub available_audio_devices: Vec<String>,
    pub audio_devices_loaded: bool,
    pub open_safety_modal_requested: bool,
    pub switch_library_id_requested: Option<String>,
    pub tidy_folders_requested: bool,
    pub replay_tour_requested: Option<TourTrack>,
    pub open_help_drawer_requested: bool,
    pub check_updates_requested: bool,
    pub open_update_modal_requested: bool,
    pub open_onnx_setup_requested: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn render_settings(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut SettingsViewState,
    scanned_history_count: usize,
    legacy_root_genre_count: usize,
    is_rescanning_db: bool,
    can_switch_library: bool,
    regene_model_installed: bool,
    ai_model_installed: bool,
    checking_for_updates: bool,
    available_update_version: Option<&str>,
    update_status_msg: Option<&str>,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> bool {
    let mut changed = false;

    if !state.audio_devices_loaded {
        state.available_audio_devices = AudioPlayer::list_output_devices();
        state.audio_devices_loaded = true;
    }

    let trimmed_query = state.search.trim().to_string();
    let is_searching = !trimmed_query.is_empty();
    let matched_ids = if is_searching {
        matching_settings_sections(&trimmed_query)
    } else {
        Vec::new()
    };

    full_width_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Settings")
                    .size(16.0)
                    .strong()
                    .color(text_primary()),
            );
            ui.add_space(8.0);
            prominent_search_bar(
                ui,
                "settings_search",
                &mut state.search,
                "Search all settings… (F3)",
                &mut state.focus_search_requested,
                220.0,
                380.0,
            );
            if is_searching {
                status_pill(
                    ui,
                    &format!("{} match(es)", matched_ids.len()),
                    if matched_ids.is_empty() {
                        accent_amber()
                    } else {
                        accent_cyan()
                    },
                );
                if ui.small_button("Clear Search").clicked() {
                    state.search.clear();
                }
            }
        });
    });

    ui.add_space(6.0);

    let avail_w = ui.available_width();
    if avail_w >= 760.0 {
        egui::SidePanel::left("settings_sidebar_nav")
            .resizable(false)
            .exact_width(188.0)
            .show_separator_line(false)
            .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(0.0, 2.0)))
            .show_inside(ui, |ui| {
                full_width_card(ui, |ui| {
                    for &tab in SettingsTab::ALL {
                        let is_active = !is_searching && state.active_tab == tab;
                        let count = if is_searching {
                            SETTINGS_SECTIONS
                                .iter()
                                .filter(|s| s.tab == tab && matched_ids.contains(&s.id))
                                .count()
                        } else {
                            0
                        };
                        let lbl = if is_searching && count > 0 {
                            format!("{} ({count})", tab.label())
                        } else {
                            tab.label().to_string()
                        };
                        if ui
                            .add_sized(
                                egui::vec2(ui.available_width(), 30.0),
                                egui::SelectableLabel::new(
                                    is_active,
                                    RichText::new(lbl).size(13.0).color(if is_active {
                                        accent_cyan()
                                    } else {
                                        text_primary()
                                    }),
                                ),
                            )
                            .clicked()
                        {
                            state.active_tab = tab;
                            state.search.clear();
                        }
                    }
                });
            });
    } else {
        full_width_card(ui, |ui| {
            toolbar_wrapped(ui, |ui| {
                for &tab in SettingsTab::ALL {
                    let is_active = !is_searching && state.active_tab == tab;
                    if styled_tab_button(ui, is_active, tab.label(), text_primary()).clicked() {
                        state.active_tab = tab;
                        state.search.clear();
                    }
                }
            });
        });
        ui.add_space(6.0);
    }

    let selected_tab = state.active_tab;
    let show_sec = |id: SettingsSectionId, tab: SettingsTab| -> bool {
        if is_searching {
            matched_ids.contains(&id)
        } else {
            selected_tab == tab
        }
    };
    let section_tab_badge = |ui: &mut Ui, tab: SettingsTab| {
        if is_searching {
            status_pill(ui, tab.label(), accent_cyan());
        }
    };

    ScrollArea::vertical().id_salt("settings_scroll").show(ui, |ui| {
        if is_searching && matched_ids.is_empty() {
            full_width_card(ui, |ui| {
                ui.label(
                    RichText::new(format!("No settings matched \"{trimmed_query}\"."))
                        .strong()
                        .color(text_primary()),
                );
                ui.add_space(4.0);
                if ui.button("Clear Search").clicked() {
                    state.search.clear();
                }
            });
            return;
        }

        if show_sec(SettingsSectionId::Theme, SettingsTab::AppearanceUi) {
        full_width_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Appearance & Color Theme")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::AppearanceUi);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    status_pill(ui, config.theme.label(), accent_cyan());
                });
            });
            ui.label(
                RichText::new("Choose a studio palette (switches immediately, including daytime light gray and low-glare gray/pastel themes).")
                    .size(12.0)
                    .color(text_muted()),
            );
            ui.separator();

            let cols = ((ui.available_width() / 245.0).floor() as usize).clamp(1, 4);
            for (row_idx, row_themes) in AppTheme::ALL.chunks(cols).enumerate() {
                if row_idx > 0 {
                    ui.add_space(8.0);
                }
                ui.columns(cols, |columns| {
                    for (idx, &t) in row_themes.iter().enumerate() {
                        let col_ui = &mut columns[idx];
                        let tp = palette_for(t);
                        let selected = config.theme == t;
                        let border_col = if selected {
                            accent_cyan()
                        } else {
                            tp.border_subtle
                        };
                        let stroke_w = if selected { 2.0_f32 } else { 1.0_f32 };

                        let card_resp = egui::Frame::none()
                            .fill(tp.bg_surface)
                            .stroke(Stroke::new(stroke_w, border_col))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::same(9.0))
                            .show(col_ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(64.0);
                                ui.horizontal(|ui| {
                                    for swatch in [
                                        tp.bg_primary,
                                        tp.bg_elevated,
                                        tp.accent_cyan,
                                        tp.accent_emerald,
                                        tp.accent_amber,
                                        tp.accent_purple,
                                    ] {
                                        let (srect, _) = ui.allocate_exact_size(
                                            egui::vec2(14.0, 14.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect(
                                            srect,
                                            Rounding::same(3.0),
                                            swatch,
                                            Stroke::new(1.0_f32, tp.border_subtle),
                                        );
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let kind_lbl = if t.is_light() { "Light" } else { "Dark" };
                                            ui.label(
                                                RichText::new(kind_lbl)
                                                    .size(10.5)
                                                    .strong()
                                                    .color(tp.accent_cyan),
                                            );
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(t.label())
                                        .size(13.0)
                                        .strong()
                                        .color(tp.text_primary),
                                );
                                ui.label(
                                    RichText::new(t.subtitle())
                                        .size(11.0)
                                        .color(tp.text_muted),
                                );
                            })
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);

                        if card_resp.clicked() && !selected {
                            config.theme = t;
                            changed = true;
                        }
                    }
                });
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(4.0);

            let current_palette = palette_for(config.theme);
            let resolved_accent = resolve_button_accent(
                current_palette,
                config.button_accent_preset,
                config.custom_button_accent_rgb,
            );

            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Button & Border Accent Color")
                        .size(13.5)
                        .strong()
                        .color(text_primary()),
                );
                status_pill(ui, config.button_accent_preset.label(), resolved_accent);
            });
            ui.label(
                RichText::new(
                    "Customize default accent buttons, active filter tabs, search borders, and hover/selection highlights (contrast is automatically preserved on dark and light themes).",
                )
                .size(11.5)
                .color(text_muted()),
            );
            ui.add_space(6.0);

            toolbar_wrapped(ui, |ui| {
                for &preset in ButtonAccentPreset::ALL {
                    let is_selected = config.button_accent_preset == preset;
                    let swatch_col = resolve_button_accent(
                        current_palette,
                        preset,
                        config.custom_button_accent_rgb,
                    );
                    let stroke = if is_selected {
                        Stroke::new(2.0_f32, swatch_col)
                    } else {
                        Stroke::new(1.0_f32, border_subtle())
                    };
                    let fill = if is_selected {
                        current_palette.hovered_bg
                    } else {
                        bg_elevated()
                    };
                    let chip_resp = egui::Frame::none()
                        .fill(fill)
                        .stroke(stroke)
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::symmetric(8.0, 5.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (srect, _) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 12.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect(
                                    srect,
                                    Rounding::same(3.0),
                                    swatch_col,
                                    Stroke::new(1.0_f32, current_palette.border_subtle),
                                );
                                ui.label(
                                    RichText::new(preset.label())
                                        .size(12.0)
                                        .color(text_primary()),
                                );
                            });
                        })
                        .response
                        .interact(egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if chip_resp.clicked() && !is_selected {
                        config.button_accent_preset = preset;
                        changed = true;
                    }
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Custom color:").size(12.0).color(text_muted()));
                if ui
                    .color_edit_button_srgb(&mut config.custom_button_accent_rgb)
                    .changed()
                {
                    config.button_accent_preset = ButtonAccentPreset::Custom;
                    changed = true;
                }
                if config.button_accent_preset != ButtonAccentPreset::ThemeDefault
                    && ui.button("Reset to Theme Default").clicked()
                {
                    config.button_accent_preset = ButtonAccentPreset::ThemeDefault;
                    changed = true;
                }

                ui.add_space(8.0);
                ui.label(RichText::new("Preview:").size(12.0).color(text_muted()));
                let _ = ui.add(
                    egui::Button::new(
                        RichText::new("Active Button")
                            .size(12.0)
                            .strong()
                            .color(text_on_primary_accent()),
                    )
                    .fill(resolved_accent),
                );
                let _ = ui.button(RichText::new("Hover Border").size(12.0));
                status_pill(ui, "Accent Pill", resolved_accent);
            });

            if config.button_accent_preset == ButtonAccentPreset::Custom {
                let raw_custom = egui::Color32::from_rgb(
                    config.custom_button_accent_rgb[0],
                    config.custom_button_accent_rgb[1],
                    config.custom_button_accent_rgb[2],
                );
                if resolved_accent != raw_custom {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!(
                            "Contrast auto-adjusted for readability on {}.",
                            config.theme.label()
                        ))
                        .size(11.0)
                        .color(text_muted()),
                    );
                }
            }
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::InterfaceDisplay, SettingsTab::AppearanceUi) {
        full_width_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Interface & Display")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::AppearanceUi);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    status_pill(
                        ui,
                        &format!("{:.1} pt", config.list_text_size),
                        accent_cyan(),
                    );
                });
            });
            ui.separator();

            if ui
                .checkbox(&mut config.show_tooltips, "Show hover tooltips")
                .changed()
            {
                changed = true;
            }
            ui.label(
                RichText::new(
                    "Controls hover tooltips on buttons and controls across all tabs (Sound Map track dot labels remain visible).",
                )
                .size(11.5)
                .color(text_muted()),
            );

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Main navigation tabs alignment:");
                if ui
                    .radio_value(&mut config.center_nav_tabs, false, "Left")
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .radio_value(&mut config.center_nav_tabs, true, "Centered")
                    .changed()
                {
                    changed = true;
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("List text size (all tabs):");
                for (lbl, size) in [
                    ("Compact 11", 11.0_f32),
                    ("Default 13", 13.0_f32),
                    ("Large 15", 15.0_f32),
                    ("XL 17", 17.0_f32),
                ] {
                    let selected = (config.list_text_size - size).abs() < 0.25;
                    if ui.selectable_label(selected, lbl).clicked() {
                        config.list_text_size = size;
                        changed = true;
                    }
                }
                if ui
                    .add(
                        egui::Slider::new(&mut config.list_text_size, 10.0..=20.0)
                            .step_by(0.5)
                            .suffix(" pt"),
                    )
                    .changed()
                {
                    changed = true;
                }
            });
            ui.label(
                RichText::new(format!(
                    "Preview ({:.1} pt):  DJ Artist - Track Title  |  Tech House  |  128.0 BPM  |  06:14",
                    config.list_text_size
                ))
                .size(config.list_text_size)
                .color(text_primary()),
            );
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::AudioPlayback, SettingsTab::AudioPlayback) {
        full_width_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Audio Playback")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::AudioPlayback);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Refresh Devices").clicked() {
                        state.available_audio_devices = AudioPlayer::list_output_devices();
                    }
                });
            });
            ui.separator();

            ui.horizontal(|ui| {
                ui.label("Audio output device:");
                let current_label = config
                    .audio_output_device
                    .as_deref()
                    .unwrap_or("System Default");

                egui::ComboBox::from_id_salt("audio_output_device_combo")
                    .selected_text(current_label)
                    .width(340.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(config.audio_output_device.is_none(), "System Default")
                            .clicked()
                        {
                            config.audio_output_device = None;
                            audio.set_output_device(None);
                            changed = true;
                        }
                        for dev in &state.available_audio_devices {
                            let selected =
                                config.audio_output_device.as_deref() == Some(dev.as_str());
                            if ui.selectable_label(selected, dev).clicked() {
                                config.audio_output_device = Some(dev.clone());
                                audio.set_output_device(Some(dev.clone()));
                                changed = true;
                            }
                        }
                    });
            });

            ui.horizontal(|ui| {
                ui.label("Playback volume:");
                let mut pct = (config.audio_volume * 100.0).round();
                if ui
                    .add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix("%"))
                    .changed()
                {
                    let vol = (pct / 100.0).clamp(0.0, 1.0);
                    config.audio_volume = vol;
                    audio.set_volume(vol);
                    changed = true;
                }
            });

            ui.horizontal_wrapped(|ui| {
                ui.label("Needle drop jump position:");
                for pct in [15u8, 25, 33, 50] {
                    let selected = config.needle_drop_percent == pct;
                    if ui.selectable_label(selected, format!("{pct}%")).clicked() {
                        config.needle_drop_percent = pct;
                        audio.set_needle_drop_percent(pct);
                        changed = true;
                    }
                }
                if ui
                    .add(egui::Slider::new(&mut config.needle_drop_percent, 5..=80).suffix("%"))
                    .changed()
                {
                    audio.set_needle_drop_percent(config.needle_drop_percent);
                    changed = true;
                }
            });
            ui.label(
                RichText::new(
                    "Sets where needle-drop preview playback jumps on tracks over 20s across Library, Re-genre Lab, Sound Map, AI Detector, and the Now Playing bar.",
                )
                .size(11.5)
                .color(text_muted()),
            );

            ui.add_space(6.0);
            changed |= ui
                .checkbox(
                    &mut config.continuous_autoplay,
                    "Auto-play next track continuously in lists (starts next track from 0:00 when current track finishes)",
                )
                .on_hover_text(
                    "Applies to Library, Re-genre Lab, AI Detector, Sound Map Neighbors, and Set Builder (also toggleable on each tab and the Now Playing bar).",
                )
                .changed();

            changed |= ui
                .checkbox(
                    &mut config.regene_auto_advance_play,
                    "Re-genre Lab: immediately play next track after Approve, Override, or Keep",
                )
                .on_hover_text(
                    "When you press Y/O/K or click Approve/Override/Keep in Re-genre Lab, jump straight to and preview the next track in the list.",
                )
                .changed();

            changed |= ui
                .checkbox(
                    &mut config.auto_play_next_on_delete,
                    "Auto-play next track after deleting a track (Library, Re-genre Lab, AI Detector)",
                )
                .on_hover_text(
                    "When you press Delete, use Move to Recycle Bin, or delete selected tracks, immediately start playing the next remaining track in the list.",
                )
                .changed();
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::ScanningSafety, SettingsTab::ScanningFiles) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Scanning & Download Safety")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::ScanningFiles);
            });
            ui.separator();

            changed |= ui
                .checkbox(
                    &mut config.instant_watch_enabled,
                    "Auto-Watch (instant filesystem watcher for newly added downloads)",
                )
                .changed();

            changed |= ui
                .checkbox(
                    &mut config.auto_watch_catchup_scan,
                    "Run catch-up scan automatically when turning Auto-Watch ON or launching MuzJetter",
                )
                .changed();

            ui.horizontal(|ui| {
                ui.label("Safety-net fallback sweep (while Auto-Watch is ON):");
                let current_label = match config.scan_interval_secs {
                    0 => "Off (Instant watch only)",
                    120 => "Every 2 min",
                    300 => "Every 5 min (Recommended)",
                    600 => "Every 10 min",
                    900 => "Every 15 min",
                    1800 => "Every 30 min",
                    _ => "Custom",
                };
                egui::ComboBox::from_id_salt("settings_safety_sweep_combo")
                    .selected_text(current_label)
                    .width(210.0)
                    .show_ui(ui, |ui| {
                        for (secs, label) in [
                            (0u64, "Off (Instant watch only)"),
                            (120, "Every 2 min"),
                            (300, "Every 5 min (Recommended)"),
                            (600, "Every 10 min"),
                            (900, "Every 15 min"),
                            (1800, "Every 30 min"),
                        ] {
                            if ui
                                .selectable_value(&mut config.scan_interval_secs, secs, label)
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
            });

            ui.horizontal(|ui| {
                ui.label("Download completion settle delay (seconds):");
                let mut delay = config.stability_delay_secs;
                if ui
                    .add(egui::DragValue::new(&mut delay).range(1..=120))
                    .changed()
                {
                    config.stability_delay_secs = delay;
                    changed = true;
                }
            });

            ui.add_space(6.0);
            ui.label(RichText::new("Scan Mode (what Downloads get processed):").strong());
            changed |= ui
                .radio_value(
                    &mut config.pack_and_app_mode,
                    false,
                    "Music (Default: sorts MP3/WAV tracks & music ZIPs by genre, plus detects sample packs & apps)",
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.pack_and_app_mode,
                    true,
                    "Packs & Apps (ignores all loose MP3/WAV files; extracts app/VST ZIPs to APPS\\ and all other ZIPs to SAMPLEPACKS\\)",
                )
                .changed();

            ui.add_space(6.0);
            ui.label(RichText::new("Loose file handling (Watch Folder -> Output Folder):").strong());
            changed |= ui
                .radio_value(
                    &mut config.copy_instead_of_move,
                    false,
                    "Move loose audio files into Output Folder (Default: keeps Downloads inbox clean)",
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.copy_instead_of_move,
                    true,
                    "Copy loose audio files (Copy Mode: keeps originals untouched in Watch Folder)",
                )
                .changed();

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(RichText::new("⚠ Review Safety Agreement").color(accent_amber()))
                    .clicked()
                {
                    state.open_safety_modal_requested = true;
                }
                if !config.acknowledged_watch_dirs.is_empty()
                    && ui
                        .small_button("Reset Watch Folder Warnings")
                        .on_hover_text("Re-enable DJ library safety prompts for previously acknowledged folders")
                        .clicked()
                {
                    config.acknowledged_watch_dirs.clear();
                    changed = true;
                }
            });
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::OutputLibraries, SettingsTab::GenresLibrary) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Output Libraries & Destination Switching")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::GenresLibrary);
            });
            ui.separator();

            ui.label(RichText::new("When selecting a different Output Folder:").strong());
            changed |= ui
                .radio_value(
                    &mut config.output_switch_behavior,
                    OutputSwitchBehavior::AskEveryTime,
                    OutputSwitchBehavior::AskEveryTime.label(),
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.output_switch_behavior,
                    OutputSwitchBehavior::SeparateLibraryPerFolder,
                    OutputSwitchBehavior::SeparateLibraryPerFolder.label(),
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.output_switch_behavior,
                    OutputSwitchBehavior::KeepCurrentDatabase,
                    OutputSwitchBehavior::KeepCurrentDatabase.label(),
                )
                .changed();

            ui.add_space(4.0);
            changed |= ui
                .checkbox(
                    &mut config.remember_watch_dir_per_library,
                    "Remember a separate Watch Folder for each Output Library (unchecked = keep current Watch Folder)",
                )
                .changed();

            if !config.library_profiles.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new("Remembered Output Libraries:").strong());
                let active_id = config.active_library_id.clone();
                let mut remove_idx: Option<usize> = None;
                for (idx, profile) in config.library_profiles.iter_mut().enumerate() {
                    let is_active = profile.id == active_id;
                    ui.horizontal_wrapped(|ui| {
                        let name_resp = ui.add(
                            egui::TextEdit::singleline(&mut profile.name)
                                .desired_width(170.0),
                        );
                        if name_resp.changed() {
                            changed = true;
                        }
                        if is_active {
                            status_pill(ui, "Active", accent_emerald());
                        }
                        status_pill(
                            ui,
                            profile.mode.label(),
                            if profile.mode.is_in_place() {
                                accent_emerald()
                            } else {
                                accent_cyan()
                            },
                        );
                        ui.label(
                            RichText::new(profile.output_dir.display().to_string())
                                .size(11.5)
                                .color(text_muted()),
                        );
                        if !is_active {
                            ui.add_enabled_ui(can_switch_library, |ui| {
                                if ui.small_button("Switch").clicked() {
                                    state.switch_library_id_requested = Some(profile.id.clone());
                                }
                            });
                            if ui
                                .small_button(RichText::new("Forget").color(accent_red()))
                                .on_hover_text("Remove profile from list (does not delete files on disk)")
                                .clicked()
                            {
                                remove_idx = Some(idx);
                            }
                        }
                    });
                }
                if let Some(idx) = remove_idx {
                    config.library_profiles.remove(idx);
                    changed = true;
                }
            }

            if !config.is_in_place_mode() {
            ui.add_space(8.0);
            ui.separator();
            ui.label(RichText::new("Output Folder Layout (MUSIC\\):").strong());
            ui.label(
                RichText::new(
                    "Sorted music genres are saved under <Output>\\MUSIC\\<Genre>\\ so APPS, DUPES, ERRORED, LOOPS, SAMPLEPACKS, SETS, AI_GENERATED, and UNKNOWN stay neatly separated at the root.",
                )
                .size(11.5)
                .color(text_muted()),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let can_tidy = config.output_dir.is_some()
                    && can_switch_library
                    && !is_rescanning_db
                    && legacy_root_genre_count > 0;
                ui.add_enabled_ui(can_tidy, |ui| {
                    if ui
                        .button(
                            RichText::new(format!(
                                "📁 Tidy {legacy_root_genre_count} Legacy Genre Folder(s) into MUSIC\\"
                            ))
                            .color(accent_emerald()),
                        )
                        .on_hover_text(
                            "Move root-level genre folders into MUSIC\\ and update SQLite catalog paths cleanly",
                        )
                        .clicked()
                    {
                        state.tidy_folders_requested = true;
                    }
                });
                if legacy_root_genre_count == 0 && config.output_dir.is_some() {
                    status_pill(ui, "All genres inside MUSIC\\", accent_emerald());
                }
            });
            }
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::DedupeZip, SettingsTab::ScanningFiles) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Duplicate Detection & ZIP Cleanup")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::ScanningFiles);
            });
            ui.separator();

            ui.label(RichText::new("Duplicate detection mode:").strong());
            changed |= ui
                .radio_value(
                    &mut config.dedupe_mode,
                    DedupeMode::ExactAndAudioFingerprint,
                    "Exact + Audio Fingerprint (Recommended: catches re-tagged & cross-format copies)",
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.dedupe_mode,
                    DedupeMode::SizeAndBlake3,
                    "Size + BLAKE3 Verified (Exact identical files only)",
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.dedupe_mode,
                    DedupeMode::StrictSizeOnly,
                    "Strict Size-Only (any file with identical byte size goes to DUPES)",
                )
                .changed();

            ui.add_space(4.0);
            changed |= ui
                .checkbox(
                    &mut config.dedupe_protect_mix_variants,
                    "Protect remixes & edits with different mix tags (e.g. Extended vs Radio Edit)",
                )
                .changed();
            changed |= ui
                .checkbox(
                    &mut config.dedupe_require_name_match,
                    "Require matching Artist/Title tokens for Audio Fingerprint duplicates (prevents unrelated lookalikes)",
                )
                .changed();
            changed |= ui
                .checkbox(
                    &mut config.dedupe_prefer_higher_quality,
                    "Prefer higher-quality format on import instead of burying lossless upgrades in DUPES\\",
                )
                .changed();

            ui.add_space(6.0);
            changed |= ui
                .checkbox(
                    &mut config.delete_to_recycle_bin,
                    "Default ZIP cleanup action to Windows Recycle Bin (safer; permanent delete stays available)",
                )
                .changed();

            ui.add_space(6.0);
            ui.label(RichText::new("When a ZIP in Music mode has ambiguous signals (could be Sample Pack or Music):").strong());
            changed |= ui
                .radio_value(
                    &mut config.ambiguous_zip_policy,
                    AmbiguousZipPolicy::AskBeforeExtracting,
                    AmbiguousZipPolicy::AskBeforeExtracting.label(),
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.ambiguous_zip_policy,
                    AmbiguousZipPolicy::DefaultToSamplePack,
                    AmbiguousZipPolicy::DefaultToSamplePack.label(),
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.ambiguous_zip_policy,
                    AmbiguousZipPolicy::AutoBestGuess,
                    AmbiguousZipPolicy::AutoBestGuess.label(),
                )
                .changed();

            if !state.custom_pack_keywords_synced {
                state.custom_pack_keywords_draft = config.custom_sample_pack_keywords.join(", ");
                state.custom_pack_keywords_synced = true;
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Custom sample-pack keywords (comma-separated):");
                let kw_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.custom_pack_keywords_draft)
                        .hint_text("e.g. splice, mypackvendor, stemkit")
                        .desired_width(260.0),
                );
                if kw_resp.changed() {
                    config.custom_sample_pack_keywords = state
                        .custom_pack_keywords_draft
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    changed = true;
                }
            });
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::DiskThresholds, SettingsTab::ScanningFiles) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Disk Space Thresholds")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::ScanningFiles);
            });
            ui.separator();

            ui.horizontal(|ui| {
                ui.label("Low disk warning threshold (GB):");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut config.low_disk_warn_gb)
                            .range(1.0..=500.0)
                            .speed(0.5),
                    )
                    .changed();
            });
            ui.horizontal(|ui| {
                ui.label("Critical auto-pause threshold (GB):");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut config.low_disk_critical_gb)
                            .range(0.5..=100.0)
                            .speed(0.25),
                    )
                    .changed();
            });
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::LibraryDisplay, SettingsTab::AppearanceUi) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Library Display")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::AppearanceUi);
            });
            ui.separator();

            changed |= ui
                .checkbox(
                    &mut config.hide_loops_in_library,
                    "Hide files in LOOPS folder from Library",
                )
                .on_hover_text(
                    "Excludes audio files stored in any LOOPS folder (or tagged LOOPS) from the Library list and Dashboard genre breakdown without deleting them from disk or the database.",
                )
                .changed();
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::DbMaintenance, SettingsTab::MaintenanceHelp) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Library Database Maintenance")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::MaintenanceHelp);
            });
            ui.separator();
            ui.label(
                RichText::new(
                    "MuzJetter automatically verifies all track references in the database at startup, removes entries for files deleted outside the app, and indexes any audio files added directly to the output folder.",
                )
                .size(12.0)
                .color(text_muted()),
            );
            ui.add_space(4.0);
            let mut rescan_clicked = false;
            responsive_split_bar(
                ui,
                "settings_db_rescan_row",
                680.0,
                |ui| {
                    if let Some(ref out_dir) = config.output_dir {
                        ui.label(
                            RichText::new(format!("Output library: {}", out_dir.display()))
                                .color(accent_cyan()),
                        );
                    } else {
                        ui.label(
                            RichText::new("Output folder not selected; rescan will still prune missing files from the database.")
                                .size(12.0)
                                .color(text_muted()),
                        );
                    }
                },
                |ui| {
                    ui.add_enabled_ui(!is_rescanning_db, |ui| {
                        let label = if is_rescanning_db {
                            "Rescanning Library Database…"
                        } else {
                            "↻ Rescan Library Database Now"
                        };
                        if ui
                            .button(RichText::new(label).color(accent_emerald()))
                            .on_hover_text(
                                "Check all track paths on disk, remove stale database entries for deleted files, and sync new files in the output folder",
                            )
                            .clicked()
                        {
                            rescan_clicked = true;
                        }
                    });
                },
            );
            if rescan_clicked {
                engine.send(EngineCommand::RescanDatabase);
            }
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::ScanHistory, SettingsTab::MaintenanceHelp) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Source Folder Scan History")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::MaintenanceHelp);
            });
            ui.separator();
            ui.label(
                RichText::new(
                    "Previously scanned audio files and ZIP archives are remembered per watch folder so subsequent scans and auto-scans ignore them and only process newly added or modified files.",
                )
                .size(12.0)
                .color(text_muted()),
            );
            ui.add_space(4.0);
            if let Some(ref watch_dir) = config.watch_dir {
                let mut reset_history_clicked = false;
                responsive_split_bar(
                    ui,
                    "settings_scan_history_row",
                    680.0,
                    |ui| {
                        ui.label(
                            RichText::new(format!(
                                "Tracked items for {}: {scanned_history_count}",
                                watch_dir.display()
                            ))
                            .color(accent_cyan()),
                        );
                    },
                    |ui| {
                        let can_reset = scanned_history_count > 0;
                        ui.add_enabled_ui(can_reset, |ui| {
                            if ui
                                .button(
                                    RichText::new("Reset Scan History for Current Folder")
                                        .color(accent_red()),
                                )
                                .on_hover_text(
                                    "Forget previously scanned source files/ZIPs in this watch folder so the next scan treats them as new",
                                )
                                .clicked()
                            {
                                reset_history_clicked = true;
                            }
                        });
                    },
                );
                if reset_history_clicked {
                    engine.send(EngineCommand::ClearScanHistory {
                        watch_dir: watch_dir.clone(),
                    });
                }
            } else {
                ui.label(
                    RichText::new("Select a Watch Folder in the top bar to view or reset its scan history.")
                        .size(12.0)
                        .color(text_muted()),
                );
            }
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::GenreMerging, SettingsTab::GenresLibrary) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Genre Folder Merging & Duplicate Prevention")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::GenresLibrary);
            });
            ui.separator();

            ui.label(
                RichText::new(
                    "When importing downloads with a genre name similar to an existing folder:",
                )
                .strong(),
            );
            for policy in [
                DuplicateGenreImportPolicy::AutoMergeTwinsQueueFuzzy,
                DuplicateGenreImportPolicy::AlwaysQueueForReview,
                DuplicateGenreImportPolicy::Off,
            ] {
                changed |= ui
                    .radio_value(
                        &mut config.duplicate_genre_import_policy,
                        policy,
                        policy.label(),
                    )
                    .on_hover_text(policy.description())
                    .changed();
            }

            ui.add_space(6.0);
            changed |= ui
                .checkbox(
                    &mut config.merge_genre_writes_tags,
                    "Write embedded audio GENRE tags when merging genre folders (keeps Rekordbox/Serato/Traktor in sync)",
                )
                .on_hover_text(
                    "When enabled, merging Genre A into Genre B also rewrites the audio file's embedded GENRE tag to match Genre B.",
                )
                .changed();

            if !config.ignored_similar_genre_pairs.is_empty() {
                ui.add_space(6.0);
                let count = config.ignored_similar_genre_pairs.len();
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Ignored similar genre pairs (Keep Separate): {count}"
                        ))
                        .size(12.0)
                        .color(text_muted()),
                    );
                    if ui
                        .small_button(format!("Reset 'Keep Separate' Pairs ({count})"))
                        .on_hover_text(
                            "Allow previously dismissed similar genre pairs to appear in Dashboard review again",
                        )
                        .clicked()
                    {
                        changed |= config.clear_ignored_similar_genre_pairs();
                    }
                });
            }
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::GenreAliases, SettingsTab::GenresLibrary) {
        full_width_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Genre Alias Rules")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::GenresLibrary);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Reset Defaults").clicked() {
                        config.genre_aliases = default_genre_aliases();
                        changed = true;
                    }
                });
            });
            ui.label(
                RichText::new("Map shorthand tags/filenames (e.g. 'dnb') to a canonical genre folder name (e.g. 'Drum & Bass').")
                    .size(12.0)
                    .color(text_muted()),
            );
            ui.separator();

            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.new_alias_key)
                        .hint_text("Alias (e.g. liquid dnb)")
                        .desired_width(160.0),
                );
                ui.label("→");
                ui.add(
                    egui::TextEdit::singleline(&mut state.new_alias_target)
                        .hint_text("Folder (e.g. Drum & Bass)")
                        .desired_width(180.0),
                );
                let can_add = !state.new_alias_key.trim().is_empty()
                    && !state.new_alias_target.trim().is_empty();
                ui.add_enabled_ui(can_add, |ui| {
                    if ui.button(RichText::new("Add Alias").color(accent_emerald())).clicked() {
                        config.genre_aliases.insert(
                            state.new_alias_key.trim().to_lowercase(),
                            state.new_alias_target.trim().to_string(),
                        );
                        state.new_alias_key.clear();
                        state.new_alias_target.clear();
                        changed = true;
                    }
                });
            });

            ui.add_space(6.0);
            let mut to_remove: Option<String> = None;
            for (k, v) in &config.genre_aliases {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).monospace().color(accent_cyan()));
                    ui.label("→");
                    ui.label(RichText::new(v).strong());
                    if ui
                        .small_button(RichText::new("Remove").color(accent_red()))
                        .clicked()
                    {
                        to_remove = Some(k.clone());
                    }
                });
            }
            if let Some(k) = to_remove {
                config.genre_aliases.remove(&k);
                changed = true;
            }
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::UpdatesModels, SettingsTab::MaintenanceHelp) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("App Updates & Offline AI Models")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::MaintenanceHelp);
            });
            ui.separator();

            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("Installed version: v{CURRENT_APP_VERSION}"))
                        .strong()
                        .color(accent_cyan()),
                );
                if ui
                    .checkbox(
                        &mut config.check_updates_on_startup,
                        "Check for updates automatically on startup",
                    )
                    .on_hover_text(
                        "Quietly check GitHub Releases for newer MuzJetter versions at launch (never interrupts offline use)",
                    )
                    .changed()
                {
                    changed = true;
                }
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!checking_for_updates, |ui| {
                    let check_lbl = if checking_for_updates {
                        "↻ Checking for Updates…"
                    } else {
                        "↻ Check for Updates Now"
                    };
                    if ui.button(check_lbl).clicked() {
                        state.check_updates_requested = true;
                    }
                });
                if let Some(new_ver) = available_update_version {
                    if ui
                        .button(
                            RichText::new(format!("⬆ Install Update v{new_ver}"))
                                .strong()
                                .color(accent_emerald()),
                        )
                        .clicked()
                    {
                        state.open_update_modal_requested = true;
                    }
                }
                if let Some(msg) = update_status_msg {
                    ui.label(RichText::new(msg).size(12.0).color(text_muted()));
                }
            });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Offline ONNX AI Models:")
                        .size(12.5)
                        .strong()
                        .color(text_muted()),
                );
                status_pill(
                    ui,
                    if regene_model_installed {
                        "✓ Discogs-EffNet400 Ready"
                    } else {
                        "Discogs-EffNet400 Not Downloaded"
                    },
                    if regene_model_installed {
                        accent_emerald()
                    } else {
                        accent_amber()
                    },
                );
                status_pill(
                    ui,
                    if ai_model_installed {
                        "✓ AI Detector Ready"
                    } else {
                        "AI Detector Not Downloaded"
                    },
                    if ai_model_installed {
                        accent_emerald()
                    } else {
                        accent_amber()
                    },
                );
                if ui
                    .button(
                        RichText::new("⬇ Setup / Download Offline AI Models")
                            .color(accent_cyan()),
                    )
                    .on_hover_text(
                        "Open the one-time ONNX setup & firewall guide (models run 100% offline once downloaded)",
                    )
                    .clicked()
                {
                    state.open_onnx_setup_requested = true;
                }
            });
        });

        ui.add_space(8.0);
        }

        if show_sec(SettingsSectionId::HelpTours, SettingsTab::MaintenanceHelp) {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Interactive Tours, Context Help & User Manual")
                        .size(15.0)
                        .strong()
                        .color(text_primary()),
                );
                section_tab_badge(ui, SettingsTab::MaintenanceHelp);
            });
            ui.separator();
            ui.label(
                RichText::new(
                    "Press F1 anywhere in MuzJetter to toggle the Context-Aware Help drawer, replay either spotlight onboarding tour, or open the printable PDF User Manual.",
                )
                .size(12.0)
                .color(text_muted()),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(
                        RichText::new("▶ Downloads Organizer Tour")
                            .strong()
                            .color(accent_cyan()),
                    )
                    .clicked()
                {
                    state.replay_tour_requested = Some(TourTrack::DownloadsOrganizer);
                }
                if ui
                    .button(
                        RichText::new("🎧 DJ Tag-Only Tour")
                            .strong()
                            .color(accent_emerald()),
                    )
                    .clicked()
                {
                    state.replay_tour_requested = Some(TourTrack::DjTagOnly);
                }
                if ui.button("❓ Open Context Help (F1)").clicked() {
                    state.open_help_drawer_requested = true;
                }
                if ui
                    .button(RichText::new("📖 Open PDF Manual").color(accent_amber()))
                    .clicked()
                {
                    open_pdf_manual();
                }
                if ui.button("🌐 Online Manual").clicked() {
                    open_online_manual();
                }
            });
        });
        }
    });

    if changed {
        engine.send(EngineCommand::UpdateConfig(config.clone()));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_search_finds_sections_across_all_tabs() {
        assert_eq!(matching_settings_sections("").len(), SETTINGS_SECTIONS.len());
        assert!(matching_settings_sections("tooltip").contains(&SettingsSectionId::InterfaceDisplay));
        assert!(matching_settings_sections("needle autoplay").contains(&SettingsSectionId::AudioPlayback));
        assert!(matching_settings_sections("blake3").contains(&SettingsSectionId::DedupeZip));
        assert!(matching_settings_sections("merge tag").contains(&SettingsSectionId::GenreMerging));
        assert!(matching_settings_sections("onnx").contains(&SettingsSectionId::UpdatesModels));
        assert!(matching_settings_sections("button accent").contains(&SettingsSectionId::Theme));
        assert!(matching_settings_sections("definitely_no_match_xyz").is_empty());
    }
}
