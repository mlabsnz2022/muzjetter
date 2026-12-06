use egui::{Color32, Margin, RichText, Rounding, Stroke, Ui, Vec2};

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
    egui::Frame::none()
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::symmetric(8.0, 3.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(color));
        });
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
    } else {
        egui::Button::new(text)
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .rounding(Rounding::same(6.0))
    };
    ui.add(btn)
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
