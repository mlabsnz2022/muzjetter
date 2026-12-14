use std::collections::BTreeMap;

use egui::{ProgressBar, RichText, Spinner, Stroke, Ui};
use muz_core::{EngineCommand, EngineHandle, TaskKind, TaskProgress};

use crate::theme::{
    accent_amber, accent_cyan, accent_red, bg_elevated, border_subtle, text_muted, text_primary,
};

pub const INLINE_TASK_STRIP_HEIGHT: f32 = 34.0;
const INLINE_TASK_MIN_WIDTH: f32 = 148.0;
const INLINE_TASK_MAX_WIDTH: f32 = 270.0;
const INLINE_TASK_GAP: f32 = 6.0;

fn short_task_label(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Scanning => "Scanning",
        TaskKind::WaitingForDownloads => "Waiting Downloads",
        TaskKind::ExtractingZip => "Extracting ZIP",
        TaskKind::VerifyingZip => "Verifying ZIP",
        TaskKind::Organizing => "Sorting Audio",
        TaskKind::DownloadingModel => "Genre Model DL",
        TaskKind::AnalyzingAudio => "Analyzing Genres",
        TaskKind::RescanningDb => "Rescanning DB",
        TaskKind::DownloadingAiModel => "AI Model DL",
        TaskKind::DetectingAi => "Detecting AI",
        TaskKind::ExportingPlaylist => "Exporting Set",
        TaskKind::TidyingFolders => "Tidying Folders",
        TaskKind::DownloadingUpdate => "App Update",
        TaskKind::AnalyzingSonicMap => "Sonic Map",
        TaskKind::MergingGenreFolders => "Merging Genres",
        TaskKind::ApplyingReGenre => "Applying Genres",
        TaskKind::ScanningDuplicates => "Finding Dupes",
    }
}

/// Computes `(visible_slot_count, slot_width_px)` so inline task cards lay out side-by-side
/// inside `avail_w` without expanding vertically.
pub fn calc_inline_task_slot_widths(
    avail_w: f32,
    task_count: usize,
    show_cancel_all: bool,
) -> (usize, f32) {
    if task_count == 0 || avail_w < 84.0 {
        return (0, 0.0);
    }
    let cancel_all_w = if show_cancel_all { 52.0 } else { 0.0 };
    let n = task_count;
    let total_gap = INLINE_TASK_GAP * (n.saturating_sub(1) as f32);
    let usable_all = (avail_w - cancel_all_w - total_gap).max(0.0);
    let per_all = usable_all / n as f32;
    if per_all >= INLINE_TASK_MIN_WIDTH {
        return (n, per_all.min(INLINE_TASK_MAX_WIDTH));
    }
    if n == 1 {
        return (1, usable_all.clamp(76.0, INLINE_TASK_MAX_WIDTH));
    }

    let overflow_pill_w = 56.0;
    let fit_budget = (avail_w - cancel_all_w - overflow_pill_w).max(0.0);
    let fit = ((fit_budget + INLINE_TASK_GAP) / (INLINE_TASK_MIN_WIDTH + INLINE_TASK_GAP)).floor()
        as usize;
    let visible = fit.clamp(1, n);
    let gaps = INLINE_TASK_GAP * (visible.saturating_sub(1) as f32);
    let w = ((fit_budget - gaps) / visible as f32).clamp(90.0, INLINE_TASK_MAX_WIDTH);
    (visible, w)
}

/// Renders active tasks horizontally (side-by-side) inside a fixed `34 px` row alongside the
/// main navigation tabs so appearing/disappearing progress bars never shift the UI below them.
pub fn render_inline_tasks_strip(
    ui: &mut Ui,
    tasks: &BTreeMap<u8, TaskProgress>,
    is_scanning: bool,
    engine: &EngineHandle,
) {
    if tasks.is_empty() && !is_scanning {
        return;
    }

    let avail_w = ui.available_width().max(0.0);
    if avail_w < 70.0 {
        return;
    }

    ui.allocate_ui_with_layout(
        egui::vec2(avail_w, INLINE_TASK_STRIP_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(INLINE_TASK_GAP, 0.0);

            if tasks.is_empty() {
                // Only `is_scanning` is true without a detailed TaskProgress entry yet
                let pill_w = avail_w.min(180.0);
                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                    .show(ui, |ui| {
                        ui.set_min_height(INLINE_TASK_STRIP_HEIGHT - 8.0);
                        ui.set_max_height(INLINE_TASK_STRIP_HEIGHT - 8.0);
                        ui.set_max_width((pill_w - 16.0).max(40.0));
                        ui.horizontal(|ui| {
                            ui.add(Spinner::new().size(11.0));
                            ui.label(
                                RichText::new("Scanning...")
                                    .size(11.5)
                                    .strong()
                                    .color(accent_cyan()),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button(RichText::new("×").size(12.0).color(accent_red()))
                                        .on_hover_text("Cancel scan")
                                        .clicked()
                                    {
                                        engine.send(EngineCommand::CancelCurrentPass);
                                    }
                                },
                            );
                        });
                    });
                return;
            }

            let show_cancel_all = tasks.len() > 1;
            let (visible_count, slot_w) =
                calc_inline_task_slot_widths(avail_w, tasks.len(), show_cancel_all);
            if visible_count == 0 {
                return;
            }

            let task_list: Vec<&TaskProgress> = tasks.values().collect();
            for task in task_list.iter().take(visible_count) {
                let badge_color = match task.kind {
                    TaskKind::WaitingForDownloads => accent_amber(),
                    _ => accent_cyan(),
                };
                let tooltip = {
                    let mut lines = Vec::new();
                    if task.total > 0 {
                        lines.push(format!(
                            "{} ({}/{})",
                            task.kind.label(),
                            task.completed,
                            task.total
                        ));
                    } else {
                        lines.push(task.kind.label().to_string());
                    }
                    if !task.current_item.is_empty() {
                        lines.push(task.current_item.clone());
                    }
                    if !task.detail.is_empty() && task.detail != task.current_item {
                        lines.push(task.detail.clone());
                    }
                    lines.join("\n")
                };

                let frame_resp = egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(7.0, 3.0))
                    .show(ui, |ui| {
                        let inner_w = (slot_w - 14.0).max(52.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(inner_w, INLINE_TASK_STRIP_HEIGHT - 6.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(4.0, 2.0);

                                // Top micro-row: spinner + concise title + (count) + cancel X
                                ui.allocate_ui_with_layout(
                                    egui::vec2(inner_w, 14.0),
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×")
                                                        .size(11.0)
                                                        .strong()
                                                        .color(accent_red()),
                                                )
                                                .frame(false)
                                                .min_size(egui::vec2(14.0, 14.0)),
                                            )
                                            .on_hover_text(format!("Cancel {}", task.kind.label()))
                                            .clicked()
                                        {
                                            engine.send(EngineCommand::CancelTask(task.kind));
                                        }

                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                ui.add(Spinner::new().size(10.0));
                                                let head = if task.total > 0 {
                                                    format!(
                                                        "{} ({}/{})",
                                                        short_task_label(task.kind),
                                                        task.completed,
                                                        task.total
                                                    )
                                                } else {
                                                    short_task_label(task.kind).to_string()
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(head)
                                                            .size(11.0)
                                                            .strong()
                                                            .color(badge_color),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    },
                                );

                                // Bottom micro-row: slim progress bar or truncated status detail
                                if task.total > 0 {
                                    let frac = task.fraction();
                                    let pct_txt = format!("{:.0}%", frac * 100.0);
                                    ui.add(
                                        ProgressBar::new(frac)
                                            .desired_width(inner_w)
                                            .desired_height(10.0)
                                            .text(
                                                RichText::new(pct_txt)
                                                    .size(9.5)
                                                    .color(text_primary()),
                                            ),
                                    );
                                } else {
                                    let msg = if !task.current_item.is_empty() {
                                        task.current_item.as_str()
                                    } else {
                                        task.detail.as_str()
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(msg).size(10.0).color(text_muted()),
                                        )
                                        .truncate(),
                                    );
                                }
                            },
                        );
                    });

                frame_resp.response.on_hover_text(tooltip);
            }

            if visible_count < task_list.len() {
                let extra_tip: Vec<String> = task_list[visible_count..]
                    .iter()
                    .map(|t| {
                        if t.total > 0 {
                            format!("{} ({}/{})", t.kind.label(), t.completed, t.total)
                        } else {
                            t.kind.label().to_string()
                        }
                    })
                    .collect();
                ui.label(
                    RichText::new(format!("+{} more", task_list.len() - visible_count))
                        .size(11.0)
                        .strong()
                        .color(text_muted()),
                )
                .on_hover_text(extra_tip.join("\n"));
            }

            if show_cancel_all
                && ui
                    .small_button(RichText::new("× All").size(11.0).color(accent_red()))
                    .on_hover_text("Cancel all active tasks")
                    .clicked()
            {
                engine.send(EngineCommand::CancelCurrentPass);
            }
        },
    );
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
        TaskKind::ScanningDuplicates => 16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_task_slots_lay_out_side_by_side_and_cap_on_narrow_widths() {
        assert_eq!(calc_inline_task_slot_widths(500.0, 0, false), (0, 0.0));

        // 1 task fits comfortably at capped max width
        let (vis1, w1) = calc_inline_task_slot_widths(500.0, 1, false);
        assert_eq!(vis1, 1);
        assert_eq!(w1, INLINE_TASK_MAX_WIDTH);

        // 3 concurrent tasks on desktop space fit side-by-side without vertical wrapping
        let (vis3, w3) = calc_inline_task_slot_widths(600.0, 3, true);
        assert_eq!(vis3, 3);
        assert!(w3 >= INLINE_TASK_MIN_WIDTH);
        let consumed = (vis3 as f32) * w3 + 52.0 + INLINE_TASK_GAP * 2.0;
        assert!(consumed <= 600.0 + 0.5);

        // Extremely narrow width caps visible cards and overflows cleanly into "+N more"
        let (vis_narrow, w_narrow) = calc_inline_task_slot_widths(280.0, 4, true);
        assert!((1..4).contains(&vis_narrow));
        assert!(w_narrow >= 90.0);
    }
}
