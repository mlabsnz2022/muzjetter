use egui::{RichText, ScrollArea, Ui};
use muz_core::{config::default_genre_aliases, AppConfig, DedupeMode, EngineCommand, EngineHandle};

use crate::audio::AudioPlayer;
use crate::theme::{card_frame, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD, ACCENT_RED, TEXT_MUTED, TEXT_PRIMARY};

#[derive(Default)]
pub struct SettingsViewState {
    pub new_alias_key: String,
    pub new_alias_target: String,
    pub available_audio_devices: Vec<String>,
    pub audio_devices_loaded: bool,
    pub open_safety_modal_requested: bool,
}

pub fn render_settings(
    ui: &mut Ui,
    config: &mut AppConfig,
    state: &mut SettingsViewState,
    scanned_history_count: usize,
    is_rescanning_db: bool,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> bool {
    let mut changed = false;

    if !state.audio_devices_loaded {
        state.available_audio_devices = AudioPlayer::list_output_devices();
        state.audio_devices_loaded = true;
    }

    ScrollArea::vertical().id_salt("settings_scroll").show(ui, |ui| {
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Audio Playback")
                        .size(15.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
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
        });

        ui.add_space(8.0);

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Scanning & Download Safety")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.separator();

            changed |= ui
                .checkbox(
                    &mut config.auto_scan_enabled,
                    "Enable periodic automatic rescan",
                )
                .changed();

            ui.horizontal(|ui| {
                ui.label("Rescan interval (seconds):");
                let mut secs = config.scan_interval_secs;
                if ui
                    .add(egui::DragValue::new(&mut secs).range(10..=86400).speed(5))
                    .changed()
                {
                    config.scan_interval_secs = secs;
                    changed = true;
                }
                ui.label(
                    RichText::new(format!("({:.1} min)", config.scan_interval_secs as f64 / 60.0))
                        .color(TEXT_MUTED),
                );
            });

            changed |= ui
                .checkbox(
                    &mut config.instant_watch_enabled,
                    "Instant filesystem watcher (detect newly added downloads immediately)",
                )
                .changed();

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
            ui.label(RichText::new("Loose file handling (Watch Folder -> Output Folder):").strong());
            changed |= ui
                .radio_value(
                    &mut config.copy_instead_of_move,
                    false,
                    "Move loose audio files into Output Folder (Default — keeps Downloads inbox clean)",
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.copy_instead_of_move,
                    true,
                    "Copy loose audio files (Copy Mode — keeps originals untouched in Watch Folder)",
                )
                .changed();

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(RichText::new("⚠ Review Safety Agreement").color(ACCENT_AMBER))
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

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Duplicate Detection & ZIP Cleanup")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.separator();

            ui.label(RichText::new("Duplicate detection mode:").strong());
            changed |= ui
                .radio_value(
                    &mut config.dedupe_mode,
                    DedupeMode::SizeAndBlake3,
                    "Size + BLAKE3 Verified (Recommended — avoids false positives on identical-length WAVs)",
                )
                .changed();
            changed |= ui
                .radio_value(
                    &mut config.dedupe_mode,
                    DedupeMode::StrictSizeOnly,
                    "Strict Size-Only (any file with identical byte size goes to DUPES)",
                )
                .changed();

            ui.add_space(6.0);
            changed |= ui
                .checkbox(
                    &mut config.delete_to_recycle_bin,
                    "Default ZIP cleanup action to Windows Recycle Bin (safer; permanent delete stays available)",
                )
                .changed();
        });

        ui.add_space(8.0);

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Disk Space Thresholds")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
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

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Library Display")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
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

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Library Database Maintenance")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.separator();
            ui.label(
                RichText::new(
                    "MuzJetter2 automatically verifies all track references in the database at startup, removes entries for files deleted outside the app, and indexes any audio files added directly to the output folder.",
                )
                .size(12.0)
                .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(ref out_dir) = config.output_dir {
                    ui.label(
                        RichText::new(format!("Output library: {}", out_dir.display()))
                            .color(ACCENT_CYAN),
                    );
                } else {
                    ui.label(
                        RichText::new("Output folder not selected — rescan will still prune missing files from the database.")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!is_rescanning_db, |ui| {
                        let label = if is_rescanning_db {
                            "Rescanning Library Database…"
                        } else {
                            "↻ Rescan Library Database Now"
                        };
                        if ui
                            .button(RichText::new(label).color(ACCENT_EMERALD))
                            .on_hover_text(
                                "Check all track paths on disk, remove stale database entries for deleted files, and sync new files in the output folder",
                            )
                            .clicked()
                        {
                            engine.send(EngineCommand::RescanDatabase);
                        }
                    });
                });
            });
        });

        ui.add_space(8.0);

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("Source Folder Scan History")
                    .size(15.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.separator();
            ui.label(
                RichText::new(
                    "Previously scanned audio files and ZIP archives are remembered per watch folder so subsequent scans and auto-scans ignore them and only process newly added or modified files.",
                )
                .size(12.0)
                .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            if let Some(ref watch_dir) = config.watch_dir {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Tracked items for {}: {scanned_history_count}",
                            watch_dir.display()
                        ))
                        .color(ACCENT_CYAN),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_reset = scanned_history_count > 0;
                        ui.add_enabled_ui(can_reset, |ui| {
                            if ui
                                .button(
                                    RichText::new("Reset Scan History for Current Folder")
                                        .color(ACCENT_RED),
                                )
                                .on_hover_text(
                                    "Forget previously scanned source files/ZIPs in this watch folder so the next scan treats them as new",
                                )
                                .clicked()
                            {
                                engine.send(EngineCommand::ClearScanHistory {
                                    watch_dir: watch_dir.clone(),
                                });
                            }
                        });
                    });
                });
            } else {
                ui.label(
                    RichText::new("Select a Watch Folder in the top bar to view or reset its scan history.")
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            }
        });

        ui.add_space(8.0);

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Genre Alias Rules")
                        .size(15.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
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
                    .color(TEXT_MUTED),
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
                    if ui.button(RichText::new("Add Alias").color(ACCENT_EMERALD)).clicked() {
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
                    ui.label(RichText::new(k).monospace().color(ACCENT_CYAN));
                    ui.label("→");
                    ui.label(RichText::new(v).strong());
                    if ui
                        .small_button(RichText::new("Remove").color(ACCENT_RED))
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
    });

    if changed {
        engine.send(EngineCommand::UpdateConfig(config.clone()));
    }
    changed
}
