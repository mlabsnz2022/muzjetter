use std::collections::BTreeSet;
use std::path::Path;

use egui::{RichText, ScrollArea, Ui};
use muz_core::{AppConfig, EngineCommand, EngineHandle, PendingZipRecord};

use crate::theme::{
    card_frame, format_bytes, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD,
    ACCENT_PURPLE, ACCENT_RED, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::views::dashboard::open_in_explorer;

#[derive(Default)]
pub struct ZipCleanupState {
    pub selected_ids: BTreeSet<i64>,
    pub confirm_permanent_ids: Option<Vec<i64>>,
}

pub fn render_zip_cleanup(
    ui: &mut Ui,
    config: &AppConfig,
    pending_zips: &[PendingZipRecord],
    state: &mut ZipCleanupState,
    engine: &EngineHandle,
) {
    // Prune stale selections that are no longer pending
    let valid_ids: BTreeSet<i64> = pending_zips.iter().map(|z| z.id).collect();
    state.selected_ids.retain(|id| valid_ids.contains(id));

    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Verified ZIP Cleanup Queue")
                    .size(16.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            status_pill(
                ui,
                &format!("{} awaiting confirmation", pending_zips.len()),
                if pending_zips.is_empty() {
                    ACCENT_EMERALD
                } else {
                    ACCENT_AMBER
                },
            );
        });
        ui.label(
            RichText::new(
                "Every ZIP below has had 100% of its audio tracks extracted and CRC32-verified. Nothing is deleted until you confirm.",
            )
            .size(12.0)
            .color(TEXT_MUTED),
        );
    });

    ui.add_space(8.0);

    if pending_zips.is_empty() {
        card_frame().show(ui, |ui| {
            ui.add_space(16.0);
            ui.label(
                RichText::new("✓ No extracted ZIP archives are waiting for cleanup.")
                    .size(14.0)
                    .color(ACCENT_EMERALD),
            );
            ui.add_space(16.0);
        });
        return;
    }

    // Multi-select bulk toolbar
    let selected_bytes: u64 = pending_zips
        .iter()
        .filter(|z| state.selected_ids.contains(&z.id))
        .map(|z| z.zip_size)
        .sum();
    let selected_vec: Vec<i64> = state.selected_ids.iter().copied().collect();
    let any_selected = !selected_vec.is_empty();

    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Select All").clicked() {
                for z in pending_zips {
                    state.selected_ids.insert(z.id);
                }
            }
            if ui.button("Select None").clicked() {
                state.selected_ids.clear();
            }

            ui.separator();

            ui.label(
                RichText::new(format!(
                    "{} selected • {} reclaimable",
                    selected_vec.len(),
                    format_bytes(selected_bytes)
                ))
                .strong()
                .color(ACCENT_CYAN),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(any_selected, |ui| {
                    if ui.button("Keep Selected").clicked() {
                        engine.send(EngineCommand::KeepPendingZips {
                            ids: selected_vec.clone(),
                        });
                        state.selected_ids.clear();
                    }

                    if config.delete_to_recycle_bin {
                        if ui
                            .button(
                                RichText::new("Delete Permanently…")
                                    .color(ACCENT_RED),
                            )
                            .clicked()
                        {
                            state.confirm_permanent_ids = Some(selected_vec.clone());
                        }
                        if ui
                            .button(
                                RichText::new("Move Selected to Recycle Bin")
                                    .strong()
                                    .color(ACCENT_AMBER),
                            )
                            .clicked()
                        {
                            engine.send(EngineCommand::DeletePendingZips {
                                ids: selected_vec.clone(),
                                permanent: false,
                            });
                            state.selected_ids.clear();
                        }
                    } else {
                        if ui
                            .button(
                                RichText::new("Move Selected to Recycle Bin")
                                    .color(ACCENT_AMBER),
                            )
                            .clicked()
                        {
                            engine.send(EngineCommand::DeletePendingZips {
                                ids: selected_vec.clone(),
                                permanent: false,
                            });
                            state.selected_ids.clear();
                        }
                        if ui
                            .button(
                                RichText::new("Delete Selected Permanently…")
                                    .strong()
                                    .color(ACCENT_RED),
                            )
                            .clicked()
                        {
                            state.confirm_permanent_ids = Some(selected_vec.clone());
                        }
                    }
                });
            });
        });
    });

    ui.add_space(6.0);

    // List of verified ZIPs with checkboxes
    ScrollArea::vertical()
        .id_salt("zip_cleanup_list")
        .show(ui, |ui| {
            for zip in pending_zips {
                let mut checked = state.selected_ids.contains(&zip.id);
                let zip_name = Path::new(&zip.zip_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&zip.zip_path);

                card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut checked, "").changed() {
                            if checked {
                                state.selected_ids.insert(zip.id);
                            } else {
                                state.selected_ids.remove(&zip.id);
                            }
                        }

                        let is_sample_pack = zip
                            .extracted_destinations
                            .iter()
                            .any(|d| d.starts_with("SAMPLEPACKS\\"));
                        let is_app_pkg = zip
                            .extracted_destinations
                            .iter()
                            .any(|d| d.starts_with("APPS\\"));

                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(zip_name).strong().size(14.0));
                                if is_sample_pack {
                                    status_pill(ui, "Sample Pack", ACCENT_PURPLE);
                                } else if is_app_pkg {
                                    status_pill(ui, "App Package", ACCENT_CYAN);
                                }
                                status_pill(
                                    ui,
                                    &format!(
                                        "✓ {}/{} CRC32-verified",
                                        zip.verified_count, zip.extracted_count
                                    ),
                                    ACCENT_EMERALD,
                                );
                                status_pill(ui, &format_bytes(zip.zip_size), ACCENT_CYAN);
                                if !zip.non_audio_files.is_empty() {
                                    status_pill(
                                        ui,
                                        &format!(
                                            "{} non-audio file(s) inside",
                                            zip.non_audio_files.len()
                                        ),
                                        ACCENT_AMBER,
                                    );
                                }
                            });

                            ui.label(
                                RichText::new(format!("Source: {}", zip.zip_path))
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );

                            if !zip.extracted_destinations.is_empty() {
                                let prefix_label = if is_sample_pack || is_app_pkg {
                                    "Extracted to:"
                                } else {
                                    "Extracted to genres:"
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "{prefix_label} {}",
                                        zip.extracted_destinations.join(", ")
                                    ))
                                    .size(11.5)
                                    .color(ACCENT_CYAN),
                                );
                            }

                            if !zip.non_audio_files.is_empty() {
                                let preview: Vec<&str> = zip
                                    .non_audio_files
                                    .iter()
                                    .take(4)
                                    .map(String::as_str)
                                    .collect();
                                let extra = zip.non_audio_files.len().saturating_sub(4);
                                let suffix = if extra > 0 {
                                    format!(" (+{extra} more)")
                                } else {
                                    String::new()
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "Non-audio items not extracted: {}{}",
                                        preview.join(", "),
                                        suffix
                                    ))
                                    .size(11.5)
                                    .color(ACCENT_AMBER),
                                );
                            }
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(parent) = Path::new(&zip.zip_path).parent() {
                                if ui.small_button("Show in Folder").clicked() {
                                    open_in_explorer(parent);
                                }
                            }
                            if ui.small_button("Keep").clicked() {
                                engine.send(EngineCommand::KeepPendingZips { ids: vec![zip.id] });
                                state.selected_ids.remove(&zip.id);
                            }
                            if ui
                                .small_button(RichText::new("Recycle").color(ACCENT_AMBER))
                                .clicked()
                            {
                                engine.send(EngineCommand::DeletePendingZips {
                                    ids: vec![zip.id],
                                    permanent: false,
                                });
                                state.selected_ids.remove(&zip.id);
                            }
                        });
                    });
                });
                ui.add_space(4.0);
            }
        });

    // Confirmation modal for Permanent Delete
    if let Some(ids) = state.confirm_permanent_ids.clone() {
        egui::Window::new("Confirm Permanent Deletion")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new(format!(
                        "Are you sure you want to PERMANENTLY delete {} ZIP archive(s)?",
                        ids.len()
                    ))
                    .strong()
                    .color(ACCENT_RED),
                );
                ui.label(
                    RichText::new("This bypasses the Windows Recycle Bin and cannot be undone.")
                        .color(TEXT_MUTED),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Yes, Delete Permanently").color(ACCENT_RED))
                        .clicked()
                    {
                        engine.send(EngineCommand::DeletePendingZips {
                            ids: ids.clone(),
                            permanent: true,
                        });
                        for id in &ids {
                            state.selected_ids.remove(id);
                        }
                        state.confirm_permanent_ids = None;
                    }
                    if ui.button("Cancel").clicked() {
                        state.confirm_permanent_ids = None;
                    }
                });
            });
    }
}
