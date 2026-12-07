use std::path::Path;

use egui::{Margin, RichText, Rounding, ScrollArea, Stroke, Ui};
use muz_core::{AmbiguousZipRecord, AppConfig, EngineCommand, EngineHandle, PendingZipRecord, ZipKind};

use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_purple, accent_red, bg_surface,
    format_bytes, full_width_card, list_text_secondary_size, list_text_size,
    responsive_split_bar, status_pill, text_muted, text_primary, tint_surface,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::selection::MultiSelectState;

#[derive(Default)]
pub struct ZipCleanupState {
    pub selection: MultiSelectState,
    pub confirm_permanent_ids: Option<Vec<i64>>,
}

pub fn render_zip_cleanup(
    ui: &mut Ui,
    config: &AppConfig,
    ambiguous_zips: &[AmbiguousZipRecord],
    pending_zips: &[PendingZipRecord],
    state: &mut ZipCleanupState,
    engine: &EngineHandle,
) {
    // Prune stale selections that are no longer pending
    let valid_ids: Vec<i64> = pending_zips.iter().map(|z| z.id).collect();
    state.selection.retain_visible(&valid_ids);

    if !ui.ctx().wants_keyboard_input() {
        if ui.input(|i| i.key_pressed(egui::Key::Space) || i.key_pressed(egui::Key::X)) {
            state.selection.toggle_highlighted_checked();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.selection.clear_highlight();
        }
    }

    if !ambiguous_zips.is_empty() {
        full_width_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("ZIPs Needing Your Classification")
                        .size(16.0)
                        .strong()
                        .color(accent_amber()),
                );
                status_pill(
                    ui,
                    &format!("{} awaiting decision", ambiguous_zips.len()),
                    accent_red(),
                );
            });
            ui.label(
                RichText::new(
                    "These archives had mixed or borderline signals in Music mode. Choose where to extract each archive so sample packs never enter your music crates.",
                )
                .size(12.0)
                .color(text_muted()),
            );
            ui.add_space(6.0);

            for az in ambiguous_zips {
                let zip_name = Path::new(&az.zip_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&az.zip_path);
                egui::Frame::none()
                    .fill(crate::theme::bg_elevated())
                    .stroke(Stroke::new(1.0_f32, crate::theme::border_subtle()))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().max(0.0));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(zip_name).strong().size(list_text_size() + 0.5));
                            status_pill(ui, &format_bytes(az.zip_size), accent_cyan());
                            status_pill(
                                ui,
                                &format!("{} audio / {} total files", az.audio_count, az.total_entries),
                                accent_amber(),
                            );
                            if let Some(avg) = az.avg_duration_secs {
                                status_pill(ui, &format!("avg {:.0}s", avg), text_muted());
                            }
                        });
                        ui.label(
                            RichText::new(format!("Why flagged: {}", az.reason))
                                .size(list_text_secondary_size())
                                .color(text_muted()),
                        );
                        ui.label(
                            RichText::new(format!("Path: {}", az.zip_path))
                                .size(list_text_secondary_size())
                                .color(text_muted()),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button(
                                    RichText::new("📦 Extract as Sample Pack")
                                        .strong()
                                        .color(accent_purple()),
                                )
                                .clicked()
                            {
                                engine.send(EngineCommand::ResolveAmbiguousZip {
                                    id: az.id,
                                    chosen_kind: ZipKind::SamplePack,
                                });
                            }
                            if ui
                                .button(
                                    RichText::new("🎵 Extract as Music Tracks")
                                        .strong()
                                        .color(accent_emerald()),
                                )
                                .clicked()
                            {
                                engine.send(EngineCommand::ResolveAmbiguousZip {
                                    id: az.id,
                                    chosen_kind: ZipKind::MusicTracks,
                                });
                            }
                            if ui
                                .button(RichText::new("⚙ Extract as App").color(accent_cyan()))
                                .clicked()
                            {
                                engine.send(EngineCommand::ResolveAmbiguousZip {
                                    id: az.id,
                                    chosen_kind: ZipKind::AppPackage,
                                });
                            }
                            if ui.small_button("Skip").clicked() {
                                engine.send(EngineCommand::DismissAmbiguousZip { id: az.id });
                            }
                        });
                    });
                ui.add_space(4.0);
            }
        });

        ui.add_space(8.0);
    }

    full_width_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Verified ZIP Cleanup Queue")
                    .size(16.0)
                    .strong()
                    .color(text_primary()),
            );
            status_pill(
                ui,
                &format!("{} awaiting confirmation", pending_zips.len()),
                if pending_zips.is_empty() {
                    accent_emerald()
                } else {
                    accent_amber()
                },
            );
        });
        ui.label(
            RichText::new(
                "Every ZIP below has had 100% of its extracted files CRC32-verified. Nothing is deleted until you confirm.",
            )
            .size(12.0)
            .color(text_muted()),
        );
    });

    ui.add_space(8.0);

    if pending_zips.is_empty() {
        full_width_card(ui, |ui| {
            ui.add_space(16.0);
            ui.label(
                RichText::new("✓ No extracted ZIP archives are waiting for cleanup.")
                    .size(14.0)
                    .color(accent_emerald()),
            );
            ui.add_space(16.0);
        });
        return;
    }

    // Multi-select bulk toolbar
    let selected_bytes: u64 = pending_zips
        .iter()
        .filter(|z| state.selection.is_checked(z.id))
        .map(|z| z.zip_size)
        .sum();
    let selected_vec: Vec<i64> = state.selection.checked_ids.iter().copied().collect();
    let any_selected = !selected_vec.is_empty();

    full_width_card(ui, |ui| {
        let mut keep_clicked = false;
        let mut recycle_clicked = false;
        let mut permanent_clicked = false;
        let selected_count = selected_vec.len();
        let highlight_count = state.selection.highlighted_ids.len();

        responsive_split_bar(
            ui,
            "zip_cleanup_batch_bar",
            880.0,
            |ui| {
                if ui.button("Select All").clicked() {
                    state.selection.select_all_checked(&valid_ids);
                }
                if ui.button("Select None").clicked() {
                    state.selection.clear_checked();
                }

                ui.separator();

                ui.label(
                    RichText::new(format!(
                        "{selected_count} selected • {} reclaimable",
                        format_bytes(selected_bytes)
                    ))
                    .strong()
                    .color(accent_cyan()),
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
                ui.add_enabled_ui(any_selected, |ui| {
                    if config.delete_to_recycle_bin {
                        if ui
                            .button(
                                RichText::new("Move Selected to Recycle Bin")
                                    .strong()
                                    .color(accent_amber()),
                            )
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
                    } else {
                        if ui
                            .button(
                                RichText::new("Delete Selected Permanently…")
                                    .strong()
                                    .color(accent_red()),
                            )
                            .clicked()
                        {
                            permanent_clicked = true;
                        }
                        if ui
                            .button(RichText::new("Move Selected to Recycle Bin").color(accent_amber()))
                            .clicked()
                        {
                            recycle_clicked = true;
                        }
                    }

                    if ui.button("Keep Selected").clicked() {
                        keep_clicked = true;
                    }
                });
            },
        );

        if keep_clicked {
            engine.send(EngineCommand::KeepPendingZips {
                ids: selected_vec.clone(),
            });
            state.selection.clear_checked();
        }
        if recycle_clicked {
            engine.send(EngineCommand::DeletePendingZips {
                ids: selected_vec.clone(),
                permanent: false,
            });
            state.selection.clear_checked();
        }
        if permanent_clicked {
            state.confirm_permanent_ids = Some(selected_vec.clone());
        }
    });

    ui.add_space(6.0);

    // List of verified ZIPs with checkboxes
    ScrollArea::vertical()
        .id_salt("zip_cleanup_list")
        .show(ui, |ui| {
            for zip in pending_zips {
                let mut checked = state.selection.is_checked(zip.id);
                let is_highlighted = state.selection.is_highlighted(zip.id);
                let (shift, ctrl) =
                    ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl || i.modifiers.command));
                let zip_name = Path::new(&zip.zip_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&zip.zip_path);

                let frame = if is_highlighted {
                    egui::Frame::none()
                        .fill(tint_surface(accent_cyan(), 0.14))
                        .stroke(Stroke::new(1.5_f32, accent_cyan()))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(12.0))
                } else {
                    egui::Frame::none()
                        .fill(bg_surface())
                        .stroke(Stroke::new(
                            1.0_f32,
                            crate::theme::border_subtle(),
                        ))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::same(12.0))
                };

                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width().max(0.0));
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut checked, "").changed() {
                            state
                                .selection
                                .handle_checkbox_toggle(&valid_ids, zip.id, checked, shift);
                        }

                        let is_sample_pack = zip
                            .extracted_destinations
                            .iter()
                            .any(|d| d.starts_with("SAMPLEPACKS\\"));
                        let is_app_pkg = zip
                            .extracted_destinations
                            .iter()
                            .any(|d| d.starts_with("APPS\\"));

                        let row_font = list_text_size();
                        let sub_font = list_text_secondary_size();
                        let info_resp = ui
                            .vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(zip_name).strong().size(row_font + 1.0),
                                    );
                                    if is_sample_pack {
                                        status_pill(ui, "Sample Pack", accent_purple());
                                    } else if is_app_pkg {
                                        status_pill(ui, "App Package", accent_cyan());
                                    }
                                    status_pill(
                                        ui,
                                        &format!(
                                            "✓ {}/{} CRC32-verified",
                                            zip.verified_count, zip.extracted_count
                                        ),
                                        accent_emerald(),
                                    );
                                    status_pill(ui, &format_bytes(zip.zip_size), accent_cyan());
                                    if !zip.non_audio_files.is_empty() {
                                        status_pill(
                                            ui,
                                            &format!(
                                                "{} non-audio file(s) inside",
                                                zip.non_audio_files.len()
                                            ),
                                            accent_amber(),
                                        );
                                    }
                                });

                                ui.label(
                                    RichText::new(format!("Source: {}", zip.zip_path))
                                        .size(sub_font)
                                        .color(text_muted()),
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
                                        .size(sub_font)
                                        .color(accent_cyan()),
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
                                        .size(sub_font)
                                        .color(accent_amber()),
                                    );
                                }
                            })
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_text("Click or Shift/Ctrl+click to highlight, then tick checkbox");

                        if info_resp.clicked() {
                            state
                                .selection
                                .handle_row_click(&valid_ids, zip.id, shift, ctrl);
                        }
                        info_resp.context_menu(|ui| {
                            if ui
                                .button(RichText::new("🗑 Move ZIP to Recycle Bin").color(accent_amber()))
                                .clicked()
                            {
                                engine.send(EngineCommand::DeletePendingZips {
                                    ids: vec![zip.id],
                                    permanent: false,
                                });
                                state.selection.checked_ids.remove(&zip.id);
                                ui.close_menu();
                            }
                            if ui.button("✓ Keep ZIP (Remove from Queue)").clicked() {
                                engine.send(EngineCommand::KeepPendingZips { ids: vec![zip.id] });
                                state.selection.checked_ids.remove(&zip.id);
                                ui.close_menu();
                            }
                            if ui
                                .button(RichText::new("Delete ZIP Permanently…").color(accent_red()))
                                .clicked()
                            {
                                state.confirm_permanent_ids = Some(vec![zip.id]);
                                ui.close_menu();
                            }
                            ui.separator();
                            if let Some(parent) = Path::new(&zip.zip_path).parent() {
                                if ui.button("📁 Show Source ZIP in Explorer").clicked() {
                                    open_in_explorer(parent);
                                    ui.close_menu();
                                }
                            }
                            if let Some(first_dest) = zip.extracted_destinations.first() {
                                if let Some(ref out_dir) = config.output_dir {
                                    let dest_dir = out_dir.join(first_dest);
                                    if dest_dir.exists()
                                        && ui.button("📂 Open Extracted Folder").clicked()
                                    {
                                        open_in_explorer(&dest_dir);
                                        ui.close_menu();
                                    }
                                }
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
                                state.selection.checked_ids.remove(&zip.id);
                            }
                            if ui
                                .small_button(RichText::new("Recycle").color(accent_amber()))
                                .clicked()
                            {
                                engine.send(EngineCommand::DeletePendingZips {
                                    ids: vec![zip.id],
                                    permanent: false,
                                });
                                state.selection.checked_ids.remove(&zip.id);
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
                    .color(accent_red()),
                );
                ui.label(
                    RichText::new("This bypasses the Windows Recycle Bin and cannot be undone.")
                        .color(text_muted()),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Yes, Delete Permanently").color(accent_red()))
                        .clicked()
                    {
                        engine.send(EngineCommand::DeletePendingZips {
                            ids: ids.clone(),
                            permanent: true,
                        });
                        for id in &ids {
                            state.selection.checked_ids.remove(id);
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
