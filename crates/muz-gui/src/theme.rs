use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{
    Color32, FontId, Margin, RichText, Rounding, Stroke, TextStyle, TextWrapMode, Ui, Vec2,
    WidgetText,
};
use muz_core::AppTheme;

#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_light: bool,
    pub bg_primary: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_extreme: Color32,
    pub border_subtle: Color32,
    pub hovered_bg: Color32,
    pub active_bg: Color32,
    pub selection_bg: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub text_on_accent: Color32,
    pub accent_cyan: Color32,
    pub accent_emerald: Color32,
    pub accent_lime: Color32,
    pub accent_amber: Color32,
    pub accent_orange: Color32,
    pub accent_red: Color32,
    pub accent_purple: Color32,
    pub accent_pink: Color32,
    pub genre_palette: [Color32; 8],
}

const fn selection_rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(
        ((r as u16 * a as u16) / 255) as u8,
        ((g as u16 * a as u16) / 255) as u8,
        ((b as u16 * a as u16) / 255) as u8,
        a,
    )
}

pub const THEMES: [ThemePalette; 8] = [
    // 0. StudioMidnight (Default dark navy-slate)
    ThemePalette {
        is_light: false,
        bg_primary: Color32::from_rgb(17, 20, 27),
        bg_surface: Color32::from_rgb(24, 29, 39),
        bg_elevated: Color32::from_rgb(32, 39, 53),
        bg_extreme: Color32::from_rgb(12, 14, 19),
        border_subtle: Color32::from_rgb(48, 57, 77),
        hovered_bg: Color32::from_rgb(42, 52, 70),
        active_bg: Color32::from_rgb(25, 78, 96),
        selection_bg: selection_rgba(34, 211, 238, 48),
        text_primary: Color32::from_rgb(236, 241, 249),
        text_muted: Color32::from_rgb(148, 163, 184),
        text_on_accent: Color32::from_rgb(12, 16, 23),
        accent_cyan: Color32::from_rgb(34, 211, 238),
        accent_emerald: Color32::from_rgb(52, 211, 153),
        accent_lime: Color32::from_rgb(163, 230, 53),
        accent_amber: Color32::from_rgb(251, 191, 36),
        accent_orange: Color32::from_rgb(251, 146, 60),
        accent_red: Color32::from_rgb(248, 113, 113),
        accent_purple: Color32::from_rgb(167, 139, 250),
        accent_pink: Color32::from_rgb(249, 168, 212),
        genre_palette: [
            Color32::from_rgb(34, 211, 238),
            Color32::from_rgb(52, 211, 153),
            Color32::from_rgb(167, 139, 250),
            Color32::from_rgb(251, 191, 36),
            Color32::from_rgb(251, 113, 133),
            Color32::from_rgb(56, 189, 248),
            Color32::from_rgb(163, 230, 53),
            Color32::from_rgb(129, 140, 248),
        ],
    },
    // 1. AbletonSlate (Mostly neutral gray with darker pastels)
    ThemePalette {
        is_light: false,
        bg_primary: Color32::from_rgb(36, 38, 41),
        bg_surface: Color32::from_rgb(45, 48, 53),
        bg_elevated: Color32::from_rgb(55, 59, 66),
        bg_extreme: Color32::from_rgb(26, 28, 31),
        border_subtle: Color32::from_rgb(73, 79, 89),
        hovered_bg: Color32::from_rgb(66, 71, 79),
        active_bg: Color32::from_rgb(58, 86, 92),
        selection_bg: selection_rgba(110, 191, 201, 46),
        text_primary: Color32::from_rgb(230, 232, 236),
        text_muted: Color32::from_rgb(156, 163, 174),
        text_on_accent: Color32::from_rgb(20, 22, 25),
        accent_cyan: Color32::from_rgb(104, 188, 198),
        accent_emerald: Color32::from_rgb(109, 191, 154),
        accent_lime: Color32::from_rgb(159, 196, 108),
        accent_amber: Color32::from_rgb(217, 174, 98),
        accent_orange: Color32::from_rgb(217, 141, 91),
        accent_red: Color32::from_rgb(217, 120, 130),
        accent_purple: Color32::from_rgb(168, 149, 214),
        accent_pink: Color32::from_rgb(214, 152, 184),
        genre_palette: [
            Color32::from_rgb(104, 188, 198),
            Color32::from_rgb(109, 191, 154),
            Color32::from_rgb(168, 149, 214),
            Color32::from_rgb(217, 174, 98),
            Color32::from_rgb(217, 120, 130),
            Color32::from_rgb(122, 174, 219),
            Color32::from_rgb(159, 196, 108),
            Color32::from_rgb(214, 152, 184),
        ],
    },
    // 2. DaytimeStudio (Anti-glare cool light gray)
    ThemePalette {
        is_light: true,
        bg_primary: Color32::from_rgb(226, 230, 236),
        bg_surface: Color32::from_rgb(242, 244, 248),
        bg_elevated: Color32::from_rgb(252, 253, 255),
        bg_extreme: Color32::from_rgb(233, 237, 243),
        border_subtle: Color32::from_rgb(188, 198, 212),
        hovered_bg: Color32::from_rgb(214, 222, 234),
        active_bg: Color32::from_rgb(198, 224, 234),
        selection_bg: selection_rgba(14, 116, 144, 44),
        text_primary: Color32::from_rgb(22, 27, 38),
        text_muted: Color32::from_rgb(78, 90, 110),
        text_on_accent: Color32::from_rgb(255, 255, 255),
        accent_cyan: Color32::from_rgb(14, 116, 144),
        accent_emerald: Color32::from_rgb(4, 120, 87),
        accent_lime: Color32::from_rgb(77, 124, 15),
        accent_amber: Color32::from_rgb(180, 83, 9),
        accent_orange: Color32::from_rgb(194, 65, 12),
        accent_red: Color32::from_rgb(185, 28, 28),
        accent_purple: Color32::from_rgb(109, 40, 217),
        accent_pink: Color32::from_rgb(190, 24, 93),
        genre_palette: [
            Color32::from_rgb(14, 116, 144),
            Color32::from_rgb(4, 120, 87),
            Color32::from_rgb(109, 40, 217),
            Color32::from_rgb(180, 83, 9),
            Color32::from_rgb(190, 24, 93),
            Color32::from_rgb(3, 105, 161),
            Color32::from_rgb(77, 124, 15),
            Color32::from_rgb(67, 56, 202),
        ],
    },
    // 3. WarmPaper (Daytime warm stone gray)
    ThemePalette {
        is_light: true,
        bg_primary: Color32::from_rgb(234, 229, 220),
        bg_surface: Color32::from_rgb(246, 242, 235),
        bg_elevated: Color32::from_rgb(253, 250, 245),
        bg_extreme: Color32::from_rgb(228, 222, 212),
        border_subtle: Color32::from_rgb(202, 194, 180),
        hovered_bg: Color32::from_rgb(225, 219, 208),
        active_bg: Color32::from_rgb(208, 225, 222),
        selection_bg: selection_rgba(15, 110, 128, 44),
        text_primary: Color32::from_rgb(34, 30, 26),
        text_muted: Color32::from_rgb(94, 86, 76),
        text_on_accent: Color32::from_rgb(255, 255, 255),
        accent_cyan: Color32::from_rgb(15, 110, 128),
        accent_emerald: Color32::from_rgb(21, 118, 78),
        accent_lime: Color32::from_rgb(77, 122, 18),
        accent_amber: Color32::from_rgb(176, 86, 12),
        accent_orange: Color32::from_rgb(192, 70, 18),
        accent_red: Color32::from_rgb(182, 34, 42),
        accent_purple: Color32::from_rgb(112, 52, 196),
        accent_pink: Color32::from_rgb(178, 36, 98),
        genre_palette: [
            Color32::from_rgb(15, 110, 128),
            Color32::from_rgb(21, 118, 78),
            Color32::from_rgb(112, 52, 196),
            Color32::from_rgb(176, 86, 12),
            Color32::from_rgb(178, 36, 98),
            Color32::from_rgb(28, 100, 158),
            Color32::from_rgb(77, 122, 18),
            Color32::from_rgb(78, 66, 184),
        ],
    },
    // 4. CatppuccinMocha (Velvety dark slate with pastel accents)
    ThemePalette {
        is_light: false,
        bg_primary: Color32::from_rgb(30, 30, 46),
        bg_surface: Color32::from_rgb(38, 38, 56),
        bg_elevated: Color32::from_rgb(49, 50, 68),
        bg_extreme: Color32::from_rgb(24, 24, 37),
        border_subtle: Color32::from_rgb(69, 71, 90),
        hovered_bg: Color32::from_rgb(62, 64, 86),
        active_bg: Color32::from_rgb(50, 78, 96),
        selection_bg: selection_rgba(137, 220, 235, 48),
        text_primary: Color32::from_rgb(205, 214, 244),
        text_muted: Color32::from_rgb(166, 173, 200),
        text_on_accent: Color32::from_rgb(17, 17, 27),
        accent_cyan: Color32::from_rgb(137, 220, 235),
        accent_emerald: Color32::from_rgb(166, 227, 161),
        accent_lime: Color32::from_rgb(198, 232, 142),
        accent_amber: Color32::from_rgb(249, 226, 175),
        accent_orange: Color32::from_rgb(250, 179, 135),
        accent_red: Color32::from_rgb(243, 139, 168),
        accent_purple: Color32::from_rgb(203, 166, 247),
        accent_pink: Color32::from_rgb(245, 194, 231),
        genre_palette: [
            Color32::from_rgb(137, 220, 235),
            Color32::from_rgb(166, 227, 161),
            Color32::from_rgb(203, 166, 247),
            Color32::from_rgb(249, 226, 175),
            Color32::from_rgb(243, 139, 168),
            Color32::from_rgb(137, 180, 250),
            Color32::from_rgb(198, 232, 142),
            Color32::from_rgb(245, 194, 231),
        ],
    },
    // 5. NordBooth (Calm arctic blue-gray)
    ThemePalette {
        is_light: false,
        bg_primary: Color32::from_rgb(46, 52, 64),
        bg_surface: Color32::from_rgb(53, 60, 74),
        bg_elevated: Color32::from_rgb(67, 76, 94),
        bg_extreme: Color32::from_rgb(36, 41, 51),
        border_subtle: Color32::from_rgb(76, 86, 106),
        hovered_bg: Color32::from_rgb(78, 88, 108),
        active_bg: Color32::from_rgb(62, 92, 112),
        selection_bg: selection_rgba(136, 192, 208, 48),
        text_primary: Color32::from_rgb(236, 239, 244),
        text_muted: Color32::from_rgb(180, 190, 208),
        text_on_accent: Color32::from_rgb(24, 28, 36),
        accent_cyan: Color32::from_rgb(136, 192, 208),
        accent_emerald: Color32::from_rgb(143, 188, 187),
        accent_lime: Color32::from_rgb(163, 190, 140),
        accent_amber: Color32::from_rgb(235, 203, 139),
        accent_orange: Color32::from_rgb(208, 135, 112),
        accent_red: Color32::from_rgb(228, 130, 138),
        accent_purple: Color32::from_rgb(180, 142, 173),
        accent_pink: Color32::from_rgb(216, 166, 184),
        genre_palette: [
            Color32::from_rgb(136, 192, 208),
            Color32::from_rgb(143, 188, 187),
            Color32::from_rgb(180, 142, 173),
            Color32::from_rgb(235, 203, 139),
            Color32::from_rgb(228, 130, 138),
            Color32::from_rgb(129, 161, 193),
            Color32::from_rgb(163, 190, 140),
            Color32::from_rgb(216, 166, 184),
        ],
    },
    // 6. TokyoNight (Deep twilight indigo)
    ThemePalette {
        is_light: false,
        bg_primary: Color32::from_rgb(26, 27, 38),
        bg_surface: Color32::from_rgb(34, 36, 54),
        bg_elevated: Color32::from_rgb(44, 48, 72),
        bg_extreme: Color32::from_rgb(20, 21, 31),
        border_subtle: Color32::from_rgb(65, 72, 104),
        hovered_bg: Color32::from_rgb(56, 62, 92),
        active_bg: Color32::from_rgb(45, 76, 108),
        selection_bg: selection_rgba(125, 207, 255, 48),
        text_primary: Color32::from_rgb(212, 220, 246),
        text_muted: Color32::from_rgb(154, 165, 206),
        text_on_accent: Color32::from_rgb(18, 20, 30),
        accent_cyan: Color32::from_rgb(125, 207, 255),
        accent_emerald: Color32::from_rgb(115, 218, 202),
        accent_lime: Color32::from_rgb(158, 206, 106),
        accent_amber: Color32::from_rgb(224, 175, 104),
        accent_orange: Color32::from_rgb(255, 158, 100),
        accent_red: Color32::from_rgb(247, 118, 142),
        accent_purple: Color32::from_rgb(187, 154, 247),
        accent_pink: Color32::from_rgb(245, 160, 210),
        genre_palette: [
            Color32::from_rgb(125, 207, 255),
            Color32::from_rgb(115, 218, 202),
            Color32::from_rgb(187, 154, 247),
            Color32::from_rgb(224, 175, 104),
            Color32::from_rgb(247, 118, 142),
            Color32::from_rgb(122, 162, 247),
            Color32::from_rgb(158, 206, 106),
            Color32::from_rgb(245, 160, 210),
        ],
    },
    // 7. BoothNight (Low-light warm charcoal + amber/crimson booth accents)
    ThemePalette {
        is_light: false,
        bg_primary: Color32::from_rgb(18, 16, 17),
        bg_surface: Color32::from_rgb(27, 23, 24),
        bg_elevated: Color32::from_rgb(38, 32, 34),
        bg_extreme: Color32::from_rgb(13, 11, 12),
        border_subtle: Color32::from_rgb(64, 52, 54),
        hovered_bg: Color32::from_rgb(52, 42, 44),
        active_bg: Color32::from_rgb(78, 46, 40),
        selection_bg: selection_rgba(224, 159, 62, 48),
        text_primary: Color32::from_rgb(238, 224, 214),
        text_muted: Color32::from_rgb(168, 146, 138),
        text_on_accent: Color32::from_rgb(16, 12, 12),
        accent_cyan: Color32::from_rgb(217, 128, 92),
        accent_emerald: Color32::from_rgb(122, 184, 142),
        accent_lime: Color32::from_rgb(166, 188, 108),
        accent_amber: Color32::from_rgb(224, 159, 62),
        accent_orange: Color32::from_rgb(224, 122, 62),
        accent_red: Color32::from_rgb(224, 96, 96),
        accent_purple: Color32::from_rgb(182, 132, 172),
        accent_pink: Color32::from_rgb(217, 138, 168),
        genre_palette: [
            Color32::from_rgb(217, 128, 92),
            Color32::from_rgb(122, 184, 142),
            Color32::from_rgb(182, 132, 172),
            Color32::from_rgb(224, 159, 62),
            Color32::from_rgb(224, 96, 96),
            Color32::from_rgb(224, 122, 62),
            Color32::from_rgb(166, 188, 108),
            Color32::from_rgb(217, 138, 168),
        ],
    },
];

static ACTIVE_THEME_IDX: AtomicUsize = AtomicUsize::new(0);

pub fn palette_for(theme: AppTheme) -> &'static ThemePalette {
    &THEMES[theme.index() % THEMES.len()]
}

pub fn palette() -> &'static ThemePalette {
    let idx = ACTIVE_THEME_IDX.load(Ordering::Relaxed);
    &THEMES[idx % THEMES.len()]
}

pub fn set_active_theme(theme: AppTheme) {
    ACTIVE_THEME_IDX.store(theme.index(), Ordering::Relaxed);
}

pub fn bg_surface() -> Color32 {
    palette().bg_surface
}
pub fn bg_elevated() -> Color32 {
    palette().bg_elevated
}
pub fn border_subtle() -> Color32 {
    palette().border_subtle
}
pub fn text_primary() -> Color32 {
    palette().text_primary
}
pub fn text_muted() -> Color32 {
    palette().text_muted
}
pub fn text_on_accent() -> Color32 {
    palette().text_on_accent
}
pub fn accent_cyan() -> Color32 {
    palette().accent_cyan
}
pub fn accent_emerald() -> Color32 {
    palette().accent_emerald
}
pub fn accent_lime() -> Color32 {
    palette().accent_lime
}
pub fn accent_amber() -> Color32 {
    palette().accent_amber
}
pub fn accent_orange() -> Color32 {
    palette().accent_orange
}
pub fn accent_red() -> Color32 {
    palette().accent_red
}
pub fn accent_purple() -> Color32 {
    palette().accent_purple
}
pub fn accent_pink() -> Color32 {
    palette().accent_pink
}

/// Blends `base` toward `tint` by `amount` (`0.0..=1.0`), producing a 100% opaque `Color32`.
pub fn blend_color(base: Color32, tint: Color32, amount: f32) -> Color32 {
    let t = amount.clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8| -> u8 {
        ((a as f32) * (1.0 - t) + (b as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        lerp(base.r(), tint.r()),
        lerp(base.g(), tint.g()),
        lerp(base.b(), tint.b()),
    )
}

pub fn tint_surface(tint: Color32, amount: f32) -> Color32 {
    blend_color(palette().bg_surface, tint, amount)
}

/// Computes opaque `(fill, border, text)` colors for status pills so selected rows
/// behind the pill never wash out pill text contrast.
pub fn status_pill_colors(p: &ThemePalette, accent: Color32) -> (Color32, Color32, Color32) {
    if p.is_light {
        (
            blend_color(p.bg_surface, accent, 0.16),
            blend_color(p.bg_surface, accent, 0.62),
            blend_color(accent, Color32::BLACK, 0.36),
        )
    } else {
        (
            blend_color(p.bg_primary, accent, 0.18),
            blend_color(p.bg_primary, accent, 0.72),
            blend_color(accent, Color32::WHITE, 0.36),
        )
    }
}

pub fn apply_theme(ctx: &egui::Context, theme: AppTheme) {
    set_active_theme(theme);
    let p = palette();

    let mut style = (*ctx.style()).clone();
    style.visuals = if p.is_light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    style.visuals.panel_fill = p.bg_primary;
    style.visuals.window_fill = p.bg_surface;
    style.visuals.extreme_bg_color = p.bg_extreme;
    style.visuals.faint_bg_color = if p.is_light {
        blend_color(p.bg_surface, p.bg_primary, 0.55)
    } else {
        p.bg_elevated
    };

    style.visuals.widgets.noninteractive.bg_fill = p.bg_surface;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);

    style.visuals.widgets.inactive.bg_fill = p.bg_elevated;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);

    style.visuals.widgets.hovered.bg_fill = p.hovered_bg;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent_cyan);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);

    style.visuals.widgets.active.bg_fill = p.active_bg;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent_cyan);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);

    style.visuals.selection.bg_fill = p.selection_bg;
    style.visuals.selection.stroke = Stroke::new(1.0_f32, p.accent_cyan);

    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);

    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::none()
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(12.0))
}

pub fn status_pill(ui: &mut Ui, text: &str, color: Color32) {
    let (fill, border, text_col) = status_pill_colors(palette(), color);
    let stroke = Stroke::new(1.0_f32, border);
    let galley =
        WidgetText::from(RichText::new(text).size(11.5).strong().color(text_col)).into_galley(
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
        ui.painter().galley(rect.min + pad, galley, text_col);
    }
}

pub fn styled_tab_button(
    ui: &mut Ui,
    selected: bool,
    label: &str,
    inactive_color: Color32,
) -> egui::Response {
    let p = palette();
    let text = if selected {
        RichText::new(label).strong().color(p.text_on_accent)
    } else {
        RichText::new(label).color(inactive_color)
    };
    let btn = if selected {
        egui::Button::new(text)
            .fill(p.accent_cyan)
            .stroke(Stroke::new(1.0_f32, p.accent_cyan))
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

pub struct SearchBarOutcome {
    pub changed: bool,
    pub has_focus: bool,
}

/// High-visibility search box with cyan border, larger text, inline clear button,
/// and `F3` select-all focus behavior so typing immediately replaces existing text.
pub fn prominent_search_bar(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    query: &mut String,
    hint: &str,
    focus_and_select_all: &mut bool,
    min_w: f32,
    max_w: f32,
) -> SearchBarOutcome {
    let mut outcome = SearchBarOutcome {
        changed: false,
        has_focus: false,
    };

    let p = palette();
    let edit_id = ui.make_persistent_id(id_salt);
    let had_focus = ui.memory(|m| m.has_focus(edit_id));
    let active = had_focus || !query.is_empty();
    let stroke_color = if had_focus {
        p.accent_cyan
    } else if active {
        Color32::from_rgba_unmultiplied(p.accent_cyan.r(), p.accent_cyan.g(), p.accent_cyan.b(), 200)
    } else {
        Color32::from_rgba_unmultiplied(p.accent_cyan.r(), p.accent_cyan.g(), p.accent_cyan.b(), 145)
    };
    let stroke_width = if had_focus { 1.5_f32 } else { 1.0_f32 };

    egui::Frame::none()
        .fill(p.bg_extreme)
        .stroke(Stroke::new(stroke_width, stroke_color))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(8.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new("🔍").size(14.0).color(p.accent_cyan));

                let reserved = if query.is_empty() { 42.0 } else { 66.0 };
                let input_w = (ui.available_width() - reserved).clamp(min_w, max_w);
                let mut output = egui::TextEdit::singleline(query)
                    .id(edit_id)
                    .frame(false)
                    .font(FontId::proportional(13.5))
                    .hint_text(RichText::new(hint).size(12.5).color(p.text_muted))
                    .desired_width(input_w)
                    .show(ui);

                if *focus_and_select_all {
                    *focus_and_select_all = false;
                    let char_len = query.chars().count();
                    let range = egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(char_len),
                    );
                    output.state.cursor.set_char_range(Some(range));
                    output.state.store(ui.ctx(), output.response.id);
                    output.response.request_focus();
                }

                if output.response.changed() {
                    outcome.changed = true;
                }
                if output.response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    output.response.surrender_focus();
                }
                outcome.has_focus = output.response.has_focus();

                if !query.is_empty()
                    && ui
                        .small_button(RichText::new("✕").strong().color(p.accent_red))
                        .on_hover_text("Clear search")
                        .clicked()
                {
                    query.clear();
                    outcome.changed = true;
                }
            });
        });

    outcome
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
    use super::*;

    fn relative_luminance(c: Color32) -> f32 {
        let lin = |v: u8| -> f32 {
            let s = v as f32 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast_ratio(a: Color32, b: Color32) -> f32 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn split_bar_breakpoint_and_hysteresis_prevent_oscillation() {
        assert!(choose_single_row_layout(1200.0, true, 900.0, 24.0));
        assert!(choose_single_row_layout(900.0, true, 900.0, 24.0));
        assert!(!choose_single_row_layout(899.0, true, 900.0, 24.0));
        assert!(!choose_single_row_layout(905.0, false, 900.0, 24.0));
        assert!(!choose_single_row_layout(923.5, false, 900.0, 24.0));
        assert!(choose_single_row_layout(924.0, false, 900.0, 24.0));
    }

    #[test]
    fn all_themes_meet_wcag_contrast_and_opaque_pill_readability() {
        for &theme in AppTheme::ALL {
            let p = palette_for(theme);
            assert_eq!(p.is_light, theme.is_light(), "Theme light flag mismatch for {theme:?}");

            let text_contrast = contrast_ratio(p.text_primary, p.bg_surface);
            assert!(
                text_contrast >= 4.5,
                "Theme {theme:?} text_primary on bg_surface contrast {text_contrast:.2} < 4.5"
            );

            let btn_contrast = contrast_ratio(p.text_on_accent, p.accent_cyan);
            assert!(
                btn_contrast >= 4.5,
                "Theme {theme:?} text_on_accent on accent_cyan contrast {btn_contrast:.2} < 4.5"
            );

            for accent in [
                p.accent_emerald,
                p.accent_cyan,
                p.accent_amber,
                p.accent_red,
                p.accent_purple,
                p.text_muted,
            ] {
                let (fill, _border, text) = status_pill_colors(p, accent);
                assert_eq!(fill.a(), 255, "Status pill fill must be opaque for {theme:?}");
                let pill_contrast = contrast_ratio(text, fill);
                assert!(
                    pill_contrast >= 4.5,
                    "Theme {theme:?} pill contrast {pill_contrast:.2} < 4.5 for accent {accent:?}"
                );
            }
        }
    }
}
