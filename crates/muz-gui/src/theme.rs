use egui::{
    Color32, Margin, RichText, Rounding, Stroke, TextStyle, TextWrapMode, Ui, Vec2, WidgetText,
};

pub const BG_PRIMARY: Color32 = Color32::from_rgb(17, 20, 27);
pub const BG_SURFACE: Color32 = Color32::from_rgb(24, 29, 39);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(32, 39, 53);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(48, 57, 77);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 241, 249);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);
pub const TEXT_ON_ACCENT: Color32 = Color32::from_rgb(12, 16, 23);

pub const ACCENT_CYAN: Color32 = Color32::from_rgb(34, 211, 238);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_LIME: Color32 = Color32::from_rgb(163, 230, 53);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const ACCENT_ORANGE: Color32 = Color32::from_rgb(251, 146, 60);
pub const ACCENT_RED: Color32 = Color32::from_rgb(248, 113, 113);
pub const ACCENT_PURPLE: Color32 = Color32::from_rgb(167, 139, 250);
pub const ACCENT_PINK: Color32 = Color32::from_rgb(249, 168, 212);

pub fn apply_studio_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = BG_PRIMARY;
    style.visuals.window_fill = BG_SURFACE;
    style.visuals.extreme_bg_color = Color32::from_rgb(12, 14, 19);
    style.visuals.faint_bg_color = BG_ELEVATED;

    style.visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    style.visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 52, 70);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);

    style.visuals.widgets.active.bg_fill = Color32::from_rgb(25, 78, 96);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);

    style.visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(34, 211, 238, 60);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_CYAN);

    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);

    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(12.0))
}

pub fn status_pill(ui: &mut Ui, text: &str, color: Color32) {
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
    let stroke = Stroke::new(
        1.0_f32,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 140),
    );
    let galley = WidgetText::from(RichText::new(text).size(11.5).strong().color(color)).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Body,
    );
    let pad = Vec2::new(8.0, 3.0);
    let desired = galley.size() + pad * 2.0;
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(rect, Rounding::same(12.0), fill, stroke);
        ui.painter().galley(rect.min + pad, galley, color);
    }
}

pub fn styled_tab_button(
    ui: &mut Ui,
    selected: bool,
    label: &str,
    inactive_color: Color32,
) -> egui::Response {
    let text = if selected {
        RichText::new(label).strong().color(TEXT_ON_ACCENT)
    } else {
        RichText::new(label).color(inactive_color)
    };
    let btn = if selected {
        egui::Button::new(text)
            .fill(ACCENT_CYAN)
            .stroke(Stroke::new(1.0_f32, ACCENT_CYAN))
            .rounding(Rounding::same(6.0))
            .wrap_mode(TextWrapMode::Extend)
    } else {
        egui::Button::new(text)
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .rounding(Rounding::same(6.0))
            .wrap_mode(TextWrapMode::Extend)
    };
    ui.add(btn)
}

/// Renders a wrapping toolbar where individual widgets stay single-line and wrap
/// cleanly between controls instead of splitting labels mid-word.
pub fn toolbar_wrapped(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
        add_contents(ui);
    });
}

/// Pure hysteresis decision helper for single-row vs two-row split toolbars.
pub fn choose_single_row_layout(
    avail_w: f32,
    prev_single_row: bool,
    needed_w: f32,
    hysteresis: f32,
) -> bool {
    if prev_single_row {
        avail_w >= needed_w
    } else {
        avail_w >= needed_w + hysteresis
    }
}

#[derive(Clone, Copy, Default)]
struct SplitBarMemory {
    initialized: bool,
    single_row: bool,
    left_w: f32,
    right_w: f32,
}

/// Renders a split toolbar with left and right control groups.
/// On wide viewports, left and right sit on one row; when available width drops below
/// what both groups require, they break cleanly into two wrapping rows with zero overlap.
pub fn responsive_split_bar(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    min_single_row_hint: f32,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) {
    let id = ui.make_persistent_id(id_salt);
    let mut mem = ui
        .data(|d| d.get_temp::<SplitBarMemory>(id))
        .unwrap_or_default();

    let avail = ui.available_width();
    let needed = if mem.left_w > 0.0 && mem.right_w > 0.0 {
        mem.left_w + mem.right_w + 18.0
    } else {
        min_single_row_hint
    };
    let prev_single = if mem.initialized {
        mem.single_row
    } else {
        avail >= min_single_row_hint
    };
    let use_single_row = choose_single_row_layout(avail, prev_single, needed, 24.0);

    if use_single_row {
        let mut left_w = 0.0_f32;
        let mut right_w = 0.0_f32;
        ui.horizontal(|ui| {
            ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
            let l = ui.horizontal(|ui| add_left(ui)).response;
            left_w = l.rect.width();
            let spacing_x = ui.spacing().item_spacing.x;
            let gap = if mem.right_w > 0.0 {
                (avail - left_w - mem.right_w - spacing_x * 2.0).max(0.0)
            } else {
                8.0
            };
            if gap > 0.5 {
                ui.add_space(gap);
            }
            let r = ui.horizontal(|ui| add_right(ui)).response;
            right_w = r.rect.width();
        });
        if (left_w - mem.left_w).abs() > 1.0
            || (right_w - mem.right_w).abs() > 1.0
            || (left_w + right_w + 18.0) > avail
        {
            ui.ctx().request_repaint();
        }
        mem = SplitBarMemory {
            initialized: true,
            single_row: true,
            left_w,
            right_w,
        };
    } else {
        toolbar_wrapped(ui, add_left);
        ui.add_space(4.0);
        toolbar_wrapped(ui, add_right);
        mem.initialized = true;
        mem.single_row = false;
    }

    ui.data_mut(|d| d.insert_temp(id, mem));
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::choose_single_row_layout;

    #[test]
    fn split_bar_breakpoint_and_hysteresis_prevent_oscillation() {
        // Wide viewport enters and stays single-row.
        assert!(choose_single_row_layout(1200.0, true, 900.0, 24.0));
        assert!(choose_single_row_layout(900.0, true, 900.0, 24.0));

        // Dropping below needed width collapses to two-row mode.
        assert!(!choose_single_row_layout(899.0, true, 900.0, 24.0));

        // While already collapsed, widening slightly above needed_w stays collapsed
        // until clearing the hysteresis band (900 + 24 = 924).
        assert!(!choose_single_row_layout(905.0, false, 900.0, 24.0));
        assert!(!choose_single_row_layout(923.5, false, 900.0, 24.0));
        assert!(choose_single_row_layout(924.0, false, 900.0, 24.0));
    }
}
