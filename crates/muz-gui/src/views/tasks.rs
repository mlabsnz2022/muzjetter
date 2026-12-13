use std::collections::BTreeMap;

use egui::{ProgressBar, RichText, Ui};
use muz_core::{EngineCommand, EngineHandle, TaskKind, TaskProgress};

use crate::theme::{accent_amber, accent_cyan, accent_red, full_width_card, text_muted};

pub fn render_active_tasks_drawer(
    ui: &mut Ui,
    tasks: &BTreeMap<u8, TaskProgress>,
    is_scanning: bool,
    engine: &EngineHandle,
) {
    if tasks.is_empty() && !is_scanning {
        return;
    }

    full_width_card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new("Active Tasks")
                    .strong()
                    .size(14.0)
                    .color(accent_cyan()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if (is_scanning || tasks.len() > 1)
                    && ui
                        .button(RichText::new("Cancel All").color(accent_red()))
                        .clicked()
                {
                    engine.send(EngineCommand::CancelCurrentPass);
                }
            });
        });

        ui.add_space(4.0);

        for task in tasks.values() {
            ui.horizontal(|ui| {
                let badge_color = match task.kind {
                    TaskKind::WaitingForDownloads => accent_amber(),
                    _ => accent_cyan(),
                };
                ui.label(
                    RichText::new(task.kind.label())
                        .strong()
                        .size(12.5)
                        .color(badge_color),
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
                        RichText::new(format!("• {}", task.current_item))
                            .size(12.0)
                            .color(text_muted()),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(RichText::new("Cancel").color(accent_red()))
                        .on_hover_text(format!("Cancel {}", task.kind.label()))
                        .clicked()
                    {
                        engine.send(EngineCommand::CancelTask(task.kind));
                    }
                });
            });

            if task.total > 0 {
                let frac = task.fraction();
                ui.add(
                    ProgressBar::new(frac)
                        .text(format!("{:.0}% - {}", frac * 100.0, task.detail))
                        .desired_height(14.0),
                );
            } else {
                ui.label(RichText::new(&task.detail).size(11.5).color(text_muted()));
            }
            ui.add_space(2.0);
        }
    });
    ui.add_space(6.0);
}

pub fn task_kind_key(kind: TaskKind) -> u8 {
    match kind {
        TaskKind::Scanning => 0,
        TaskKind::WaitingForDownloads => 1,
        TaskKind::ExtractingZip => 2,
        TaskKind::VerifyingZip => 3,
        TaskKind::Organizing => 4,
        TaskKind::DownloadingModel => 5,
        TaskKind::AnalyzingAudio => 6,
        TaskKind::RescanningDb => 7,
        TaskKind::DownloadingAiModel => 8,
        TaskKind::DetectingAi => 9,
        TaskKind::ExportingPlaylist => 10,
        TaskKind::TidyingFolders => 11,
        TaskKind::DownloadingUpdate => 12,
        TaskKind::AnalyzingSonicMap => 13,
        TaskKind::MergingGenreFolders => 14,
        TaskKind::ApplyingReGenre => 15,
    }
}
