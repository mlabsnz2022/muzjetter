use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use egui::{
    Color32, FontId, Margin, RichText, Rounding, Stroke, TextStyle, TextWrapMode, Ui, Vec2,
    WidgetText,
};
use muz_core::{AppTheme, ButtonAccentPreset};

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
static ACTIVE_PRIMARY_ACCENT_RGB: AtomicU32 = AtomicU32::new(0);
static ACTIVE_LIST_TEXT_SIZE_BITS: AtomicU32 = AtomicU32::new(13.0_f32.to_bits());

pub fn set_list_text_size(size: f32) {
    let clamped = if size.is_finite() {
        size.clamp(10.0, 20.0)
    } else {
        13.0
    };
    ACTIVE_LIST_TEXT_SIZE_BITS.store(clamped.to_bits(), Ordering::Relaxed);
}

pub fn list_text_size() -> f32 {
    let v = f32::from_bits(ACTIVE_LIST_TEXT_SIZE_BITS.load(Ordering::Relaxed));
    if v.is_finite() {
        v.clamp(10.0, 20.0)
    } else {
        13.0
    }
}

pub fn list_text_secondary_size() -> f32 {
    (list_text_size() - 1.5).max(9.5)
}

pub fn list_header_height() -> f32 {
    (list_text_size() + 11.0).max(24.0)
}

pub fn list_row_height(base: f32) -> f32 {
    (list_text_size() * 1.9 + 4.0).max(base)
}

pub fn list_two_line_row_height(base: f32) -> f32 {
    (list_text_size() + list_text_secondary_size() + 10.0).max(base)
}

pub fn apply_ui_preferences(ctx: &egui::Context, show_tooltips: bool, list_text_size: f32) {
    set_list_text_size(list_text_size);
    ctx.style_mut(|style| {
        if show_tooltips {
            style.interaction.tooltip_delay = 0.5;
            style.interaction.tooltip_grace_time = 0.2;
            style.interaction.show_tooltips_only_when_still = true;
            style.explanation_tooltips = false;
            style.url_in_tooltip = true;
        } else {
            style.interaction.tooltip_delay = 1_000_000.0;
            style.interaction.tooltip_grace_time = 0.0;
            style.interaction.show_tooltips_only_when_still = true;
            style.explanation_tooltips = false;
            style.url_in_tooltip = false;
        }
    });
}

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
    let encoded = ACTIVE_PRIMARY_ACCENT_RGB.load(Ordering::Relaxed);
    if encoded & 0xFF00_0000 != 0 {
        Color32::from_rgb(
            ((encoded >> 16) & 0xFF) as u8,
            ((encoded >> 8) & 0xFF) as u8,
            (encoded & 0xFF) as u8,
        )
    } else {
        palette().accent_cyan
    }
}
pub fn text_on_primary_accent() -> Color32 {
    best_text_on_fill(accent_cyan())
}
pub fn accent_emerald() -> Color32 {
    palette().accent_emerald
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
    let (fill, border, mut text) = if p.is_light {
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
    };
    if contrast_ratio(text, fill) < 4.5 {
        let target = if p.is_light {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        for _ in 0..14 {
            let mid = 0.5 * (lo + hi);
            let candidate = blend_color(text, target, mid);
            if contrast_ratio(candidate, fill) >= 4.55 {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        text = blend_color(text, target, hi);
    }
    (fill, border, text)
}

/// Ensures an accent color maintains >= 4.5:1 contrast against both `bg_surface`
/// and `bg_elevated` in the given theme palette by adjusting luminance if needed.
pub fn adapt_custom_accent_for_theme(raw: Color32, p: &ThemePalette) -> Color32 {
    let min_contrast = |c: Color32| -> f32 {
        contrast_ratio(c, p.bg_surface).min(contrast_ratio(c, p.bg_elevated))
    };
    if min_contrast(raw) >= 4.5 {
        return raw;
    }
    let target = if p.is_light {
        Color32::from_rgb(16, 20, 28)
    } else {
        Color32::WHITE
    };
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        let candidate = blend_color(raw, target, mid);
        if min_contrast(candidate) >= 4.55 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let adjusted = blend_color(raw, target, hi);
    if min_contrast(adjusted) >= 4.5 {
        adjusted
    } else {
        target
    }
}

pub fn resolve_button_accent(
    p: &ThemePalette,
    preset: ButtonAccentPreset,
    custom_rgb: [u8; 3],
) -> Color32 {
    let raw = match preset {
        ButtonAccentPreset::ThemeDefault => return p.accent_cyan,
        ButtonAccentPreset::SlateSilver => {
            if p.is_light {
                Color32::from_rgb(71, 85, 105)
            } else {
                Color32::from_rgb(203, 213, 225)
            }
        }
        ButtonAccentPreset::SkyBlue => {
            if p.is_light {
                Color32::from_rgb(29, 78, 216)
            } else {
                Color32::from_rgb(96, 165, 250)
            }
        }
        ButtonAccentPreset::IndigoViolet => {
            if p.is_light {
                Color32::from_rgb(91, 63, 209)
            } else {
                Color32::from_rgb(165, 148, 252)
            }
        }
        ButtonAccentPreset::Emerald => {
            if p.is_light {
                Color32::from_rgb(4, 120, 87)
            } else {
                Color32::from_rgb(52, 211, 153)
            }
        }
        ButtonAccentPreset::AmberGold => {
            if p.is_light {
                Color32::from_rgb(146, 72, 6)
            } else {
                Color32::from_rgb(251, 191, 36)
            }
        }
        ButtonAccentPreset::CoralOrange => {
            if p.is_light {
                Color32::from_rgb(184, 58, 12)
            } else {
                Color32::from_rgb(251, 146, 60)
            }
        }
        ButtonAccentPreset::RosePink => {
            if p.is_light {
                Color32::from_rgb(182, 22, 88)
            } else {
                Color32::from_rgb(244, 114, 182)
            }
        }
        ButtonAccentPreset::Custom => {
            Color32::from_rgb(custom_rgb[0], custom_rgb[1], custom_rgb[2])
        }
    };
    adapt_custom_accent_for_theme(raw, p)
}

pub fn apply_theme(
    ctx: &egui::Context,
    theme: AppTheme,
    preset: ButtonAccentPreset,
    custom_rgb: [u8; 3],
) {
    set_active_theme(theme);
    let p = palette();
    let active_accent = resolve_button_accent(p, preset, custom_rgb);
    let encoded = 0xFF00_0000_u32
        | ((active_accent.r() as u32) << 16)
        | ((active_accent.g() as u32) << 8)
        | (active_accent.b() as u32);
    ACTIVE_PRIMARY_ACCENT_RGB.store(encoded, Ordering::Relaxed);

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
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, active_accent);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);

    style.visuals.widgets.active.bg_fill = if preset == ButtonAccentPreset::ThemeDefault {
        p.active_bg
    } else {
        blend_color(p.bg_elevated, active_accent, if p.is_light { 0.22 } else { 0.28 })
    };
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, active_accent);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);

    style.visuals.selection.bg_fill = if preset == ButtonAccentPreset::ThemeDefault {
        p.selection_bg
    } else {
        selection_rgba(
            active_accent.r(),
            active_accent.g(),
            active_accent.b(),
            if p.is_light { 44 } else { 48 },
        )
    };
    style.visuals.selection.stroke = Stroke::new(1.0_f32, active_accent);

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

pub fn full_width_card<R>(
    ui: &mut Ui,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width().max(0.0));
        add_contents(ui)
    })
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

fn srgb_luminance(c: Color32) -> f32 {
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

pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let la = srgb_luminance(a);
    let lb = srgb_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

pub fn best_text_on_fill(fill: Color32) -> Color32 {
    let dark = Color32::from_rgb(12, 16, 23);
    let light = Color32::from_rgb(248, 250, 252);
    let dark_c = contrast_ratio(dark, fill);
    let light_c = contrast_ratio(light, fill);
    if dark_c >= light_c {
        if dark_c >= 4.5 {
            dark
        } else {
            Color32::BLACK
        }
    } else if light_c >= 4.5 {
        light
    } else {
        Color32::WHITE
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NavTabColors {
    pub selected_fill: Color32,
    pub inactive_fg: Color32,
}

pub fn nav_home_colors_for(p: &ThemePalette) -> NavTabColors {
    if p.is_light {
        NavTabColors {
            selected_fill: Color32::from_rgb(71, 82, 96),
            inactive_fg: Color32::from_rgb(71, 82, 96),
        }
    } else {
        NavTabColors {
            selected_fill: Color32::from_rgb(218, 224, 232),
            inactive_fg: Color32::from_rgb(226, 232, 240),
        }
    }
}

pub fn nav_sonic_colors_for(p: &ThemePalette) -> NavTabColors {
    // Per-theme pastel yellow tuned so dark text on selected fill and inactive text on bg_elevated stay >= 4.5:1.
    let idx = THEMES
        .iter()
        .position(|t| t.bg_primary == p.bg_primary)
        .unwrap_or(0);
    match idx {
        // StudioMidnight
        0 => NavTabColors {
            selected_fill: Color32::from_rgb(248, 232, 138),
            inactive_fg: Color32::from_rgb(248, 232, 138),
        },
        // AbletonSlate
        1 => NavTabColors {
            selected_fill: Color32::from_rgb(232, 217, 138),
            inactive_fg: Color32::from_rgb(232, 217, 138),
        },
        // DaytimeStudio
        2 => NavTabColors {
            selected_fill: Color32::from_rgb(246, 226, 124),
            inactive_fg: Color32::from_rgb(122, 86, 4),
        },
        // WarmPaper
        3 => NavTabColors {
            selected_fill: Color32::from_rgb(244, 222, 118),
            inactive_fg: Color32::from_rgb(120, 84, 6),
        },
        // CatppuccinMocha
        4 => NavTabColors {
            selected_fill: Color32::from_rgb(249, 226, 175),
            inactive_fg: Color32::from_rgb(249, 226, 175),
        },
        // NordBooth
        5 => NavTabColors {
            selected_fill: Color32::from_rgb(235, 215, 148),
            inactive_fg: Color32::from_rgb(235, 215, 148),
        },
        // TokyoNight
        6 => NavTabColors {
            selected_fill: Color32::from_rgb(245, 228, 146),
            inactive_fg: Color32::from_rgb(245, 228, 146),
        },
        // BoothNight & fallback
        _ => NavTabColors {
            selected_fill: Color32::from_rgb(232, 208, 132),
            inactive_fg: Color32::from_rgb(232, 208, 132),
        },
    }
}

fn nav_selected_ring_and_strip(p: &ThemePalette, fill: Color32) -> (Color32, Color32) {
    let bright_fill = p.is_light || srgb_luminance(fill) > 0.45;
    let ring = if bright_fill {
        blend_color(fill, Color32::BLACK, 0.28)
    } else {
        blend_color(fill, Color32::WHITE, 0.42)
    };
    let bar = if bright_fill {
        blend_color(fill, Color32::BLACK, 0.52)
    } else {
        Color32::WHITE
    };
    (ring, bar)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTabIcon {
    Home,
    LibraryNote,
    SonicPlanet,
    ZipArchive,
    ReGenreCycle,
    AiRobot,
}

#[cfg(test)]
impl NavTabIcon {
    pub const ALL: [Self; 6] = [
        Self::Home,
        Self::LibraryNote,
        Self::SonicPlanet,
        Self::ZipArchive,
        Self::ReGenreCycle,
        Self::AiRobot,
    ];
}

pub fn nav_tab_colors_for(p: &ThemePalette, icon: NavTabIcon) -> NavTabColors {
    match icon {
        NavTabIcon::Home => nav_home_colors_for(p),
        NavTabIcon::LibraryNote => NavTabColors {
            selected_fill: p.accent_lime,
            inactive_fg: p.accent_lime,
        },
        NavTabIcon::SonicPlanet => nav_sonic_colors_for(p),
        NavTabIcon::ZipArchive => NavTabColors {
            selected_fill: p.accent_orange,
            inactive_fg: p.accent_orange,
        },
        NavTabIcon::ReGenreCycle => NavTabColors {
            selected_fill: p.accent_purple,
            inactive_fg: p.accent_purple,
        },
        NavTabIcon::AiRobot => NavTabColors {
            selected_fill: p.accent_pink,
            inactive_fg: p.accent_pink,
        },
    }
}

fn paint_cycle_arc_arrow(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    start_deg: f32,
    end_deg: f32,
    fg: Color32,
) {
    let steps = 12usize;
    let start = start_deg.to_radians();
    let end = end_deg.to_radians();
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = start + (end - start) * (i as f32 / steps as f32);
        pts.push(egui::pos2(
            center.x + radius * t.cos(),
            center.y + radius * t.sin(),
        ));
    }
    painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, fg)));

    let base = egui::pos2(
        center.x + radius * end.cos(),
        center.y + radius * end.sin(),
    );
    let tangent = egui::vec2(-end.sin(), end.cos());
    let radial = egui::vec2(end.cos(), end.sin());
    let tip = base + tangent * 3.8;
    let w1 = base - tangent * 0.4 + radial * 2.8;
    let w2 = base - tangent * 0.4 - radial * 2.8;
    painter.add(egui::Shape::convex_polygon(
        vec![tip, w1, w2],
        fg,
        Stroke::NONE,
    ));
}

fn paint_nav_tab_icon(
    painter: &egui::Painter,
    icon: NavTabIcon,
    c: egui::Pos2,
    fg: Color32,
    bg_cutout: Color32,
) {
    match icon {
        NavTabIcon::Home => {
            let roof = [
                egui::pos2(c.x - 8.0, c.y - 0.5),
                egui::pos2(c.x, c.y - 7.5),
                egui::pos2(c.x + 8.0, c.y - 0.5),
            ];
            painter.line_segment([roof[0], roof[1]], Stroke::new(2.0_f32, fg));
            painter.line_segment([roof[1], roof[2]], Stroke::new(2.0_f32, fg));
            let walls = [
                egui::pos2(c.x - 5.5, c.y - 1.5),
                egui::pos2(c.x - 5.5, c.y + 6.5),
                egui::pos2(c.x + 5.5, c.y + 6.5),
                egui::pos2(c.x + 5.5, c.y - 1.5),
            ];
            painter.line_segment([walls[0], walls[1]], Stroke::new(1.75_f32, fg));
            painter.line_segment([walls[1], walls[2]], Stroke::new(1.75_f32, fg));
            painter.line_segment([walls[2], walls[3]], Stroke::new(1.75_f32, fg));
            let door_rect = egui::Rect::from_min_max(
                egui::pos2(c.x - 2.0, c.y + 1.5),
                egui::pos2(c.x + 2.0, c.y + 6.5),
            );
            painter.rect_stroke(door_rect, Rounding::same(1.0), Stroke::new(1.4_f32, fg));
        }
        NavTabIcon::LibraryNote => {
            // Bold beamed double eighth note
            let left_head = egui::pos2(c.x - 4.6, c.y + 4.8);
            let right_head = egui::pos2(c.x + 4.4, c.y + 3.4);
            painter.circle_filled(left_head, 2.65, fg);
            painter.circle_filled(right_head, 2.65, fg);

            let left_stem_x = c.x - 2.55;
            let right_stem_x = c.x + 6.45;
            painter.line_segment(
                [
                    egui::pos2(left_stem_x, c.y + 4.5),
                    egui::pos2(left_stem_x, c.y - 5.0),
                ],
                Stroke::new(2.1_f32, fg),
            );
            painter.line_segment(
                [
                    egui::pos2(right_stem_x, c.y + 3.1),
                    egui::pos2(right_stem_x, c.y - 6.5),
                ],
                Stroke::new(2.1_f32, fg),
            );
            let beam = vec![
                egui::pos2(left_stem_x - 1.0, c.y - 3.9),
                egui::pos2(left_stem_x - 1.0, c.y - 6.7),
                egui::pos2(right_stem_x + 1.0, c.y - 8.2),
                egui::pos2(right_stem_x + 1.0, c.y - 5.4),
            ];
            painter.add(egui::Shape::convex_polygon(beam, fg, Stroke::NONE));
        }
        NavTabIcon::SonicPlanet => {
            // Stylized Saturn planet with tilted ring
            let rx = 9.6_f32;
            let ry = 3.0_f32;
            let angle = -0.384_f32;
            let (sin_a, cos_a) = angle.sin_cos();
            let ring_pt = |theta: f32| -> egui::Pos2 {
                let lx = rx * theta.cos();
                let ly = ry * theta.sin();
                egui::pos2(c.x + lx * cos_a - ly * sin_a, c.y + lx * sin_a + ly * cos_a)
            };

            let steps = 16usize;
            let back_pts: Vec<egui::Pos2> = (0..=steps)
                .map(|i| {
                    let t = std::f32::consts::PI
                        + std::f32::consts::PI * (i as f32 / steps as f32);
                    ring_pt(t)
                })
                .collect();
            painter.add(egui::Shape::line(back_pts, Stroke::new(1.7_f32, fg)));

            painter.circle_filled(c, 5.1, fg);

            let cutout_pts: Vec<egui::Pos2> = (0..=steps)
                .map(|i| {
                    let t = 0.22 + (std::f32::consts::PI - 0.44) * (i as f32 / steps as f32);
                    ring_pt(t)
                })
                .collect();
            painter.add(egui::Shape::line(
                cutout_pts,
                Stroke::new(3.4_f32, bg_cutout),
            ));

            let front_pts: Vec<egui::Pos2> = (0..=steps)
                .map(|i| ring_pt(std::f32::consts::PI * (i as f32 / steps as f32)))
                .collect();
            painter.add(egui::Shape::line(front_pts, Stroke::new(1.9_f32, fg)));
        }
        NavTabIcon::ZipArchive => {
            // Archive box with lid and zipper teeth detail
            let lid_rect = egui::Rect::from_min_max(
                egui::pos2(c.x - 7.8, c.y - 6.8),
                egui::pos2(c.x + 7.8, c.y - 3.2),
            );
            let body_rect = egui::Rect::from_min_max(
                egui::pos2(c.x - 6.3, c.y - 3.2),
                egui::pos2(c.x + 6.3, c.y + 7.2),
            );
            painter.rect_stroke(lid_rect, Rounding::same(2.0), Stroke::new(1.75_f32, fg));
            painter.rect_stroke(body_rect, Rounding::same(2.0), Stroke::new(1.75_f32, fg));

            let pull_rect = egui::Rect::from_min_max(
                egui::pos2(c.x - 1.7, c.y - 2.0),
                egui::pos2(c.x + 1.7, c.y + 0.6),
            );
            painter.rect_filled(pull_rect, Rounding::same(1.0), fg);
            painter.line_segment(
                [egui::pos2(c.x - 2.2, c.y + 2.0), egui::pos2(c.x + 0.3, c.y + 2.0)],
                Stroke::new(1.6_f32, fg),
            );
            painter.line_segment(
                [egui::pos2(c.x - 0.3, c.y + 3.7), egui::pos2(c.x + 2.2, c.y + 3.7)],
                Stroke::new(1.6_f32, fg),
            );
            painter.line_segment(
                [egui::pos2(c.x - 2.2, c.y + 5.4), egui::pos2(c.x + 0.3, c.y + 5.4)],
                Stroke::new(1.6_f32, fg),
            );
        }
        NavTabIcon::ReGenreCycle => {
            // Twin circular cycling arrows
            paint_cycle_arc_arrow(painter, c, 6.4, -150.0, -38.0, fg);
            paint_cycle_arc_arrow(painter, c, 6.4, 30.0, 142.0, fg);
        }
        NavTabIcon::AiRobot => {
            // Stylized robot head with antenna, ear nubs, bold eyes, and visor mouth
            painter.line_segment(
                [egui::pos2(c.x, c.y - 4.0), egui::pos2(c.x, c.y - 7.0)],
                Stroke::new(1.7_f32, fg),
            );
            painter.circle_filled(egui::pos2(c.x, c.y - 7.7), 1.65, fg);

            let left_ear = egui::Rect::from_min_max(
                egui::pos2(c.x - 8.6, c.y - 1.2),
                egui::pos2(c.x - 6.6, c.y + 2.4),
            );
            let right_ear = egui::Rect::from_min_max(
                egui::pos2(c.x + 6.6, c.y - 1.2),
                egui::pos2(c.x + 8.6, c.y + 2.4),
            );
            painter.rect_filled(left_ear, Rounding::same(1.0), fg);
            painter.rect_filled(right_ear, Rounding::same(1.0), fg);

            let head_rect = egui::Rect::from_min_max(
                egui::pos2(c.x - 6.6, c.y - 4.0),
                egui::pos2(c.x + 6.6, c.y + 6.8),
            );
            painter.rect_stroke(head_rect, Rounding::same(3.0), Stroke::new(1.85_f32, fg));

            painter.circle_filled(egui::pos2(c.x - 2.6, c.y - 0.1), 1.65, fg);
            painter.circle_filled(egui::pos2(c.x + 2.6, c.y - 0.1), 1.65, fg);
            painter.line_segment(
                [egui::pos2(c.x - 2.9, c.y + 3.6), egui::pos2(c.x + 2.9, c.y + 3.6)],
                Stroke::new(1.75_f32, fg),
            );
        }
    }
}

pub fn primary_nav_tab_icon_button(
    ui: &mut Ui,
    icon: NavTabIcon,
    selected: bool,
    badge_count: Option<usize>,
    tooltip: &str,
) -> egui::Response {
    let p = palette();
    let colors = nav_tab_colors_for(p, icon);
    let r = if selected {
        let (ring, bar_col) = nav_selected_ring_and_strip(p, colors.selected_fill);
        let resp = ui.add(
            egui::Button::new("")
                .fill(colors.selected_fill)
                .stroke(Stroke::new(2.0_f32, ring))
                .rounding(Rounding::same(8.0))
                .min_size(Vec2::new(46.0, 34.0)),
        );
        let bar_rect = egui::Rect::from_min_max(
            egui::pos2(resp.rect.left() + 8.0, resp.rect.bottom() - 3.5),
            egui::pos2(resp.rect.right() - 8.0, resp.rect.bottom() - 0.5),
        );
        ui.painter()
            .rect_filled(bar_rect, Rounding::same(2.0), bar_col);
        resp
    } else {
        ui.add(
            egui::Button::new("")
                .fill(p.bg_elevated)
                .stroke(Stroke::new(1.0_f32, p.border_subtle))
                .rounding(Rounding::same(8.0))
                .min_size(Vec2::new(46.0, 34.0)),
        )
    };

    if ui.is_rect_visible(r.rect) {
        let (fg, bg_cutout) = if selected {
            (
                best_text_on_fill(colors.selected_fill),
                colors.selected_fill,
            )
        } else {
            (colors.inactive_fg, p.bg_elevated)
        };
        let c = r.rect.center()
            + if selected {
                egui::vec2(0.0, -1.0)
            } else {
                egui::Vec2::ZERO
            };
        let painter = ui.painter();
        paint_nav_tab_icon(painter, icon, c, fg, bg_cutout);

        if let Some(count) = badge_count.filter(|&n| n > 0) {
            let badge_txt = if count > 99 {
                "99+".to_string()
            } else {
                count.to_string()
            };
            let (badge_fill, badge_fg, badge_border) = if selected {
                (p.bg_primary, p.text_primary, colors.selected_fill)
            } else {
                (
                    colors.selected_fill,
                    best_text_on_fill(colors.selected_fill),
                    p.bg_surface,
                )
            };
            let font = egui::FontId::proportional(9.5);
            let galley = painter.layout_no_wrap(badge_txt, font, badge_fg);
            let bw = (galley.size().x + 6.5).max(14.0);
            let bh = 14.0;
            let badge_rect = egui::Rect::from_min_size(
                egui::pos2(r.rect.right() + 4.0 - bw, r.rect.top() - 4.0),
                egui::vec2(bw, bh),
            );
            painter.rect(
                badge_rect,
                Rounding::same(7.0),
                badge_fill,
                Stroke::new(1.0_f32, badge_border),
            );
            let text_pos = egui::pos2(
                badge_rect.center().x - galley.size().x * 0.5,
                badge_rect.center().y - galley.size().y * 0.5,
            );
            painter.galley(text_pos, galley, badge_fg);
        }
    }

    r.on_hover_text(tooltip)
}

pub fn styled_tab_button(
    ui: &mut Ui,
    selected: bool,
    label: &str,
    inactive_color: Color32,
) -> egui::Response {
    let p = palette();
    let primary = accent_cyan();
    let btn = if selected {
        let fg = best_text_on_fill(primary);
        let ring = if p.is_light || srgb_luminance(primary) > 0.45 {
            blend_color(primary, Color32::BLACK, 0.25)
        } else {
            blend_color(primary, Color32::WHITE, 0.35)
        };
        let text = RichText::new(label).size(13.0).strong().color(fg);
        egui::Button::new(text)
            .fill(primary)
            .stroke(Stroke::new(1.5_f32, ring))
            .rounding(Rounding::same(7.0))
            .min_size(Vec2::new(0.0, 27.0))
            .wrap_mode(TextWrapMode::Extend)
    } else {
        let text = RichText::new(label).size(13.0).color(inactive_color);
        egui::Button::new(text)
            .fill(blend_color(p.bg_surface, p.bg_elevated, 0.7))
            .stroke(Stroke::new(1.0_f32, p.border_subtle))
            .rounding(Rounding::same(7.0))
            .min_size(Vec2::new(0.0, 27.0))
            .wrap_mode(TextWrapMode::Extend)
    };
    ui.add(btn)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiIcon {
    ArrowUp,
    ArrowDown,
    Trash,
    Close,
    OpenFolder,
    Export,
    Refresh,
    Headphones,
    Undo,
    Redo,
    Play,
    Pause,
    Stop,
    VolumeOn,
    VolumeMuted,
    Search,
    Tag,
    Plus,
}

pub fn paint_ui_icon(
    painter: &egui::Painter,
    icon: UiIcon,
    c: egui::Pos2,
    s: f32,
    fg: Color32,
) {
    let sw = (1.65 * s).clamp(1.2, 2.4);
    match icon {
        UiIcon::ArrowUp => {
            let pts = [
                egui::pos2(c.x - 4.0 * s, c.y + 2.0 * s),
                egui::pos2(c.x, c.y - 2.6 * s),
                egui::pos2(c.x + 4.0 * s, c.y + 2.0 * s),
            ];
            painter.line_segment([pts[0], pts[1]], Stroke::new(sw, fg));
            painter.line_segment([pts[1], pts[2]], Stroke::new(sw, fg));
        }
        UiIcon::ArrowDown => {
            let pts = [
                egui::pos2(c.x - 4.0 * s, c.y - 2.0 * s),
                egui::pos2(c.x, c.y + 2.6 * s),
                egui::pos2(c.x + 4.0 * s, c.y - 2.0 * s),
            ];
            painter.line_segment([pts[0], pts[1]], Stroke::new(sw, fg));
            painter.line_segment([pts[1], pts[2]], Stroke::new(sw, fg));
        }
        UiIcon::Trash => {
            // Lid + handle
            painter.line_segment(
                [
                    egui::pos2(c.x - 2.0 * s, c.y - 5.2 * s),
                    egui::pos2(c.x + 2.0 * s, c.y - 5.2 * s),
                ],
                Stroke::new(sw * 0.9, fg),
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - 5.2 * s, c.y - 3.6 * s),
                    egui::pos2(c.x + 5.2 * s, c.y - 3.6 * s),
                ],
                Stroke::new(sw, fg),
            );
            // Bin trapezoid outline
            let tl = egui::pos2(c.x - 4.0 * s, c.y - 3.2 * s);
            let tr = egui::pos2(c.x + 4.0 * s, c.y - 3.2 * s);
            let bl = egui::pos2(c.x - 3.1 * s, c.y + 5.0 * s);
            let br = egui::pos2(c.x + 3.1 * s, c.y + 5.0 * s);
            painter.line_segment([tl, bl], Stroke::new(sw * 0.9, fg));
            painter.line_segment([bl, br], Stroke::new(sw * 0.9, fg));
            painter.line_segment([br, tr], Stroke::new(sw * 0.9, fg));
            // Vertical ribs
            painter.line_segment(
                [
                    egui::pos2(c.x - 1.3 * s, c.y - 1.0 * s),
                    egui::pos2(c.x - 1.0 * s, c.y + 3.2 * s),
                ],
                Stroke::new(sw * 0.8, fg),
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + 1.3 * s, c.y - 1.0 * s),
                    egui::pos2(c.x + 1.0 * s, c.y + 3.2 * s),
                ],
                Stroke::new(sw * 0.8, fg),
            );
        }
        UiIcon::Close => {
            let d = 3.8 * s;
            painter.line_segment(
                [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
                Stroke::new(sw, fg),
            );
            painter.line_segment(
                [egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)],
                Stroke::new(sw, fg),
            );
        }
        UiIcon::OpenFolder => {
            let folder_pts = vec![
                egui::pos2(c.x - 5.5 * s, c.y - 4.0 * s),
                egui::pos2(c.x - 1.5 * s, c.y - 4.0 * s),
                egui::pos2(c.x - 0.2 * s, c.y - 2.3 * s),
                egui::pos2(c.x + 5.5 * s, c.y - 2.3 * s),
                egui::pos2(c.x + 5.5 * s, c.y + 4.2 * s),
                egui::pos2(c.x - 5.5 * s, c.y + 4.2 * s),
            ];
            painter.add(egui::Shape::closed_line(
                folder_pts,
                Stroke::new(sw * 0.9, fg),
            ));
            painter.line_segment(
                [
                    egui::pos2(c.x - 4.2 * s, c.y + 0.3 * s),
                    egui::pos2(c.x + 4.8 * s, c.y + 0.3 * s),
                ],
                Stroke::new(sw * 0.8, fg),
            );
        }
        UiIcon::Export => {
            // Up arrow out of tray
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y + 1.2 * s),
                    egui::pos2(c.x, c.y - 5.0 * s),
                ],
                Stroke::new(sw, fg),
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - 2.8 * s, c.y - 2.2 * s),
                    egui::pos2(c.x, c.y - 5.0 * s),
                ],
                Stroke::new(sw, fg),
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + 2.8 * s, c.y - 2.2 * s),
                    egui::pos2(c.x, c.y - 5.0 * s),
                ],
                Stroke::new(sw, fg),
            );
            let tray = [
                egui::pos2(c.x - 5.0 * s, c.y + 1.5 * s),
                egui::pos2(c.x - 5.0 * s, c.y + 4.6 * s),
                egui::pos2(c.x + 5.0 * s, c.y + 4.6 * s),
                egui::pos2(c.x + 5.0 * s, c.y + 1.5 * s),
            ];
            painter.line_segment([tray[0], tray[1]], Stroke::new(sw, fg));
            painter.line_segment([tray[1], tray[2]], Stroke::new(sw, fg));
            painter.line_segment([tray[2], tray[3]], Stroke::new(sw, fg));
        }
        UiIcon::Refresh => {
            paint_cycle_arc_arrow(painter, c, 4.9 * s, -45.0, 250.0, fg);
        }
        UiIcon::Headphones => {
            let steps = 12usize;
            let r = 5.2 * s;
            let mut arch = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let t = std::f32::consts::PI + (std::f32::consts::PI * (i as f32 / steps as f32));
                arch.push(egui::pos2(
                    c.x + r * t.cos(),
                    c.y + 0.6 * s + r * t.sin(),
                ));
            }
            painter.add(egui::Shape::line(arch, Stroke::new(sw, fg)));
            let left_cup = egui::Rect::from_center_size(
                egui::pos2(c.x - 4.8 * s, c.y + 2.2 * s),
                egui::vec2(2.6 * s, 4.8 * s),
            );
            let right_cup = egui::Rect::from_center_size(
                egui::pos2(c.x + 4.8 * s, c.y + 2.2 * s),
                egui::vec2(2.6 * s, 4.8 * s),
            );
            painter.rect_filled(left_cup, Rounding::same(1.2 * s), fg);
            painter.rect_filled(right_cup, Rounding::same(1.2 * s), fg);
        }
        UiIcon::Undo => {
            paint_cycle_arc_arrow(painter, egui::pos2(c.x + 0.5 * s, c.y + 1.2 * s), 4.6 * s, 25.0, -155.0, fg);
        }
        UiIcon::Redo => {
            paint_cycle_arc_arrow(painter, egui::pos2(c.x - 0.5 * s, c.y + 1.2 * s), 4.6 * s, 155.0, 335.0, fg);
        }
        UiIcon::Play => {
            let tri = vec![
                egui::pos2(c.x - 3.2 * s, c.y - 4.4 * s),
                egui::pos2(c.x + 4.4 * s, c.y),
                egui::pos2(c.x - 3.2 * s, c.y + 4.4 * s),
            ];
            painter.add(egui::Shape::convex_polygon(tri, fg, Stroke::NONE));
        }
        UiIcon::Pause => {
            let left = egui::Rect::from_center_size(
                egui::pos2(c.x - 2.3 * s, c.y),
                egui::vec2(2.2 * s, 8.2 * s),
            );
            let right = egui::Rect::from_center_size(
                egui::pos2(c.x + 2.3 * s, c.y),
                egui::vec2(2.2 * s, 8.2 * s),
            );
            painter.rect_filled(left, Rounding::same(0.8 * s), fg);
            painter.rect_filled(right, Rounding::same(0.8 * s), fg);
        }
        UiIcon::Stop => {
            let box_rect = egui::Rect::from_center_size(c, egui::vec2(7.6 * s, 7.6 * s));
            painter.rect_filled(box_rect, Rounding::same(1.4 * s), fg);
        }
        UiIcon::VolumeOn => {
            let cone = vec![
                egui::pos2(c.x - 5.0 * s, c.y - 2.0 * s),
                egui::pos2(c.x - 2.4 * s, c.y - 2.0 * s),
                egui::pos2(c.x + 0.4 * s, c.y - 4.4 * s),
                egui::pos2(c.x + 0.4 * s, c.y + 4.4 * s),
                egui::pos2(c.x - 2.4 * s, c.y + 2.0 * s),
                egui::pos2(c.x - 5.0 * s, c.y + 2.0 * s),
            ];
            painter.add(egui::Shape::convex_polygon(cone, fg, Stroke::NONE));
            painter.line_segment(
                [
                    egui::pos2(c.x + 2.6 * s, c.y - 2.2 * s),
                    egui::pos2(c.x + 2.6 * s, c.y + 2.2 * s),
                ],
                Stroke::new(sw * 0.85, fg),
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + 4.8 * s, c.y - 3.8 * s),
                    egui::pos2(c.x + 4.8 * s, c.y + 3.8 * s),
                ],
                Stroke::new(sw * 0.85, fg),
            );
        }
        UiIcon::VolumeMuted => {
            let cone = vec![
                egui::pos2(c.x - 5.0 * s, c.y - 2.0 * s),
                egui::pos2(c.x - 2.4 * s, c.y - 2.0 * s),
                egui::pos2(c.x + 0.4 * s, c.y - 4.4 * s),
                egui::pos2(c.x + 0.4 * s, c.y + 4.4 * s),
                egui::pos2(c.x - 2.4 * s, c.y + 2.0 * s),
                egui::pos2(c.x - 5.0 * s, c.y + 2.0 * s),
            ];
            painter.add(egui::Shape::convex_polygon(cone, fg, Stroke::NONE));
            painter.line_segment(
                [
                    egui::pos2(c.x + 2.2 * s, c.y - 2.4 * s),
                    egui::pos2(c.x + 5.6 * s, c.y + 2.4 * s),
                ],
                Stroke::new(sw * 0.9, fg),
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + 5.6 * s, c.y - 2.4 * s),
                    egui::pos2(c.x + 2.2 * s, c.y + 2.4 * s),
                ],
                Stroke::new(sw * 0.9, fg),
            );
        }
        UiIcon::Search => {
            let center = egui::pos2(c.x - 1.2 * s, c.y - 1.2 * s);
            painter.circle_stroke(center, 3.6 * s, Stroke::new(sw, fg));
            painter.line_segment(
                [
                    egui::pos2(c.x + 1.4 * s, c.y + 1.4 * s),
                    egui::pos2(c.x + 4.8 * s, c.y + 4.8 * s),
                ],
                Stroke::new(sw, fg),
            );
        }
        UiIcon::Tag => {
            let pts = vec![
                egui::pos2(c.x - 4.8 * s, c.y - 4.5 * s),
                egui::pos2(c.x + 0.2 * s, c.y - 4.5 * s),
                egui::pos2(c.x + 5.0 * s, c.y + 0.3 * s),
                egui::pos2(c.x + 0.3 * s, c.y + 5.0 * s),
                egui::pos2(c.x - 4.8 * s, c.y + 0.1 * s),
            ];
            painter.add(egui::Shape::closed_line(pts, Stroke::new(sw * 0.9, fg)));
            painter.circle_filled(egui::pos2(c.x - 2.3 * s, c.y - 2.2 * s), 1.1 * s, fg);
        }
        UiIcon::Plus => {
            let d = 4.2 * s;
            painter.line_segment(
                [egui::pos2(c.x - d, c.y), egui::pos2(c.x + d, c.y)],
                Stroke::new(sw, fg),
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y - d), egui::pos2(c.x, c.y + d)],
                Stroke::new(sw, fg),
            );
        }
    }
}

pub fn ui_icon_button(ui: &mut Ui, icon: UiIcon, size: Vec2, color: Color32) -> egui::Response {
    let p = palette();
    let enabled = ui.is_enabled();
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    if ui.is_rect_visible(rect) {
        let fg = if !enabled {
            p.text_muted.gamma_multiply(0.55)
        } else {
            color
        };
        let fill = if enabled && resp.is_pointer_button_down_on() {
            p.active_bg
        } else if enabled && resp.hovered() {
            p.hovered_bg
        } else {
            blend_color(p.bg_surface, p.bg_elevated, 0.7)
        };
        let stroke_col = if enabled && resp.hovered() {
            blend_color(p.border_subtle, color, 0.35)
        } else {
            p.border_subtle
        };
        ui.painter().rect(
            rect,
            Rounding::same(5.0),
            fill,
            Stroke::new(1.0_f32, stroke_col),
        );
        let scale = (size.x.min(size.y) / 22.0).clamp(0.78, 1.3);
        paint_ui_icon(ui.painter(), icon, rect.center(), scale, fg);
    }
    resp
}

pub fn compact_vector_toggle_button(
    ui: &mut Ui,
    active: bool,
    icon: UiIcon,
    active_color: Color32,
) -> egui::Response {
    let p = palette();
    let size = Vec2::new(30.0, 27.0);
    let enabled = ui.is_enabled();
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    if ui.is_rect_visible(rect) {
        let (fill, border, fg) = if active {
            let ring = if p.is_light || srgb_luminance(active_color) > 0.45 {
                blend_color(active_color, Color32::BLACK, 0.25)
            } else {
                blend_color(active_color, Color32::WHITE, 0.35)
            };
            (active_color, ring, best_text_on_fill(active_color))
        } else {
            let base = if enabled && resp.hovered() {
                p.hovered_bg
            } else {
                blend_color(p.bg_surface, p.bg_elevated, 0.7)
            };
            let fg_col = if enabled {
                active_color
            } else {
                p.text_muted.gamma_multiply(0.55)
            };
            (base, p.border_subtle, fg_col)
        };
        ui.painter().rect(
            rect,
            Rounding::same(7.0),
            fill,
            Stroke::new(if active { 1.5_f32 } else { 1.0_f32 }, border),
        );
        paint_ui_icon(ui.painter(), icon, rect.center(), 1.05, fg);
    }
    resp
}

pub fn is_set_builder_focused(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new("muz_panel_focus_set_builder")))
        .unwrap_or(false)
}

pub fn set_set_builder_focused(ctx: &egui::Context, focused: bool) {
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::new("muz_panel_focus_set_builder"), focused);
    });
}

pub fn context_menu_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::none()
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(10.0))
        .shadow(egui::epaint::Shadow {
            offset: egui::vec2(0.0, 6.0),
            blur: 14.0,
            spread: 0.0,
            color: Color32::from_black_alpha(150),
        })
}

fn format_scrubber_time(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

/// High-contrast DJ playhead scrubber. Returns `(dragged, committed, clicked)`.
pub fn render_playhead_scrubber(
    ui: &mut Ui,
    width: f32,
    height: f32,
    pos_secs: &mut f64,
    total_secs: f64,
    needle_drop_pct: Option<u8>,
) -> (bool, bool, bool) {
    let p = palette();
    let total = total_secs.max(0.1);
    let (rect, mut resp) =
        ui.allocate_exact_size(Vec2::new(width.max(70.0), height.max(16.0)), egui::Sense::click_and_drag());
    resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    let horizontal_pad = 6.0_f32;
    let bar_left = rect.left() + horizontal_pad;
    let bar_right = (rect.right() - horizontal_pad).max(bar_left + 10.0);
    let bar_w = (bar_right - bar_left).max(1.0);

    let mut wheel_scrubbed = false;
    if let Some((dy, fine_shift)) = consume_ctrl_wheel_delta(ui.ctx(), resp.hovered() || resp.dragged()) {
        *pos_secs = compute_wheel_scrub_secs(*pos_secs, total, dy, fine_shift);
        wheel_scrubbed = true;
    }

    if let Some(px) = resp
        .interact_pointer_pos()
        .filter(|_| resp.dragged() || resp.clicked())
        .map(|pt| pt.x)
    {
        let new_frac = ((px - bar_left) / bar_w).clamp(0.0, 1.0) as f64;
        *pos_secs = new_frac * total;
    } else if resp.drag_stopped() {
        if let Some(px) = ui.ctx().input(|i| i.pointer.interact_pos()).map(|pt| pt.x) {
            let new_frac = ((px - bar_left) / bar_w).clamp(0.0, 1.0) as f64;
            *pos_secs = new_frac * total;
        }
    }

    let frac = (*pos_secs / total).clamp(0.0, 1.0) as f32;
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let cy = rect.center().y;
        let track_h = if resp.hovered() || resp.dragged() {
            7.5
        } else {
            6.5
        };
        let track_rect = egui::Rect::from_min_max(
            egui::pos2(bar_left, cy - track_h * 0.5),
            egui::pos2(bar_right, cy + track_h * 0.5),
        );
        let channel_fill = if p.is_light {
            blend_color(p.bg_extreme, p.border_subtle, 0.35)
        } else {
            p.bg_extreme
        };
        let channel_stroke = blend_color(p.border_subtle, p.text_muted, 0.25);
        painter.rect(
            track_rect,
            Rounding::same(track_h * 0.5),
            channel_fill,
            Stroke::new(1.0_f32, channel_stroke),
        );

        let accent = accent_cyan();
        let play_x = bar_left + bar_w * frac;
        if frac > 0.002 {
            let filled_rect = egui::Rect::from_min_max(
                egui::pos2(bar_left, track_rect.top()),
                egui::pos2(play_x.max(bar_left + track_h * 0.5), track_rect.bottom()),
            );
            painter.rect_filled(filled_rect, Rounding::same(track_h * 0.5), accent);
        }

        if let Some(pct) = needle_drop_pct.filter(|&v| v > 0 && v < 100) {
            let nx = bar_left + bar_w * (pct as f32 / 100.0);
            painter.line_segment(
                [
                    egui::pos2(nx, track_rect.top() - 2.0),
                    egui::pos2(nx, track_rect.bottom() + 2.0),
                ],
                Stroke::new(1.25_f32, p.accent_amber.gamma_multiply(0.8)),
            );
        }

        let active_hover = resp.hovered() || resp.dragged();
        let thumb_r = if resp.dragged() {
            7.6
        } else if active_hover {
            6.8
        } else {
            5.4
        };
        let thumb_pos = egui::pos2(play_x, cy);
        let thumb_core = if p.is_light { p.bg_elevated } else { Color32::WHITE };
        painter.circle_filled(thumb_pos, thumb_r + 1.5, accent.gamma_multiply(0.32));
        painter.circle(
            thumb_pos,
            thumb_r,
            thumb_core,
            Stroke::new(2.0_f32, accent),
        );
    }

    if resp.hovered() || resp.dragged() {
        if let Some(hpos) = ui.ctx().pointer_hover_pos() {
            let hover_frac = ((hpos.x - bar_left) / bar_w).clamp(0.0, 1.0) as f64;
            let hover_secs = hover_frac * total;
            resp = resp.on_hover_text(format!(
                "Seek to {} • Ctrl+Wheel: Quick scrub (Shift for fine)",
                format_scrubber_time(hover_secs)
            ));
        }
    }

    let dragged = resp.dragged();
    let committed = wheel_scrubbed || resp.drag_stopped() || (resp.clicked() && !dragged);
    let clicked = resp.clicked();
    (dragged, committed, clicked)
}

/// Consumes mouse-wheel delta when `hovered` and `Ctrl`/`Cmd` is held,
/// clearing scroll/zoom events so surrounding `ScrollArea`s and UI zoom stay idle.
pub fn consume_ctrl_wheel_delta(ctx: &egui::Context, hovered: bool) -> Option<(f32, bool)> {
    if !hovered {
        return None;
    }
    let result = ctx.input_mut(|i| {
        let ctrl = i.modifiers.ctrl || i.modifiers.command;
        if !ctrl {
            return None;
        }
        let shift = i.modifiers.shift;
        let mut dy = if i.raw_scroll_delta.y.abs() >= 0.001 {
            i.raw_scroll_delta.y
        } else if shift && i.raw_scroll_delta.x.abs() >= 0.001 {
            // egui flips MouseWheel delta.y into delta.x when Shift is held
            i.raw_scroll_delta.x
        } else if i.smooth_scroll_delta.y.abs() >= 0.001 {
            i.smooth_scroll_delta.y
        } else if shift && i.smooth_scroll_delta.x.abs() >= 0.001 {
            i.smooth_scroll_delta.x
        } else {
            0.0
        };
        if dy.abs() < 0.001 {
            for ev in &i.events {
                if let egui::Event::MouseWheel { unit, delta, .. } = ev {
                    let px = match unit {
                        egui::MouseWheelUnit::Point => delta.y,
                        egui::MouseWheelUnit::Line => delta.y * 40.0,
                        egui::MouseWheelUnit::Page => delta.y * 200.0,
                    };
                    dy += px;
                }
            }
        }
        if dy.abs() < 0.001 {
            return None;
        }
        i.smooth_scroll_delta = egui::Vec2::ZERO;
        i.raw_scroll_delta = egui::Vec2::ZERO;
        i.events.retain(|e| {
            !matches!(
                e,
                egui::Event::MouseWheel { .. } | egui::Event::Zoom(_)
            )
        });
        Some((dy, shift))
    });
    if result.is_some() {
        let suppress_id = egui::Id::new("muz_suppress_zoom_this_pass");
        let prev_zoom = ctx.options(|o| o.zoom_with_keyboard);
        if prev_zoom {
            ctx.data_mut(|d| d.insert_temp(suppress_id, true));
            ctx.options_mut(|o| o.zoom_with_keyboard = false);
        }
    }
    result
}

/// Restores `zoom_with_keyboard` on frames after `consume_ctrl_wheel_delta` suppressed a Ctrl+Wheel zoom.
pub fn restore_ctrl_wheel_zoom_flag(ctx: &egui::Context) {
    let suppress_id = egui::Id::new("muz_suppress_zoom_this_pass");
    if ctx.data_mut(|d| d.get_temp::<bool>(suppress_id)).unwrap_or(false) {
        ctx.data_mut(|d| d.insert_temp(suppress_id, false));
        ctx.options_mut(|o| o.zoom_with_keyboard = true);
    }
}

/// Computes target playback position (in seconds) after a `Ctrl+MouseWheel` notch over a playbar.
pub fn compute_wheel_scrub_secs(
    current_secs: f64,
    total_secs: f64,
    scroll_y: f32,
    fine_shift: bool,
) -> f64 {
    let total = total_secs.max(0.1);
    let notches = (scroll_y / 40.0) as f64;
    let step = if fine_shift {
        1.5
    } else if total < 20.0 {
        (total * 0.12).max(0.5)
    } else {
        (total * 0.045).clamp(5.0, 20.0)
    };
    (current_secs + notches * step).clamp(0.0, total)
}

/// Computes normalized volume (`0.0..=1.0`) after a `Ctrl+MouseWheel` notch over the volume knob.
pub fn compute_wheel_volume(current_vol: f32, scroll_y: f32, fine_shift: bool) -> f32 {
    let notches = scroll_y / 40.0;
    let step = if fine_shift { 0.02 } else { 0.05 };
    (current_vol + notches * step).clamp(0.0, 1.0)
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct VolumeKnobOutcome {
    pub volume: f32,
    pub volume_changed: bool,
    pub drag_committed: bool,
    pub toggle_mute: bool,
}

/// Compact rotary Master Volume dial with drag, Ctrl+MouseWheel, right/middle-click mute,
/// and double-click default reset (`85%`).
pub fn render_volume_knob(ui: &mut Ui, volume: f32, is_muted: bool) -> VolumeKnobOutcome {
    let mut out = VolumeKnobOutcome {
        volume: volume.clamp(0.0, 1.0),
        ..Default::default()
    };

    let p = palette();
    let pct_val = (out.volume * 100.0).round() as u8;
    let tip = format!(
        "Master Volume: {}%{} • Drag or Ctrl+Wheel to adjust (Shift for fine) • Click % or Right-click to mute • Double-click to reset (85%)",
        pct_val,
        if is_muted { " (Muted)" } else { "" }
    );

    let (knob_resp, pct_resp) = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(28.0, 28.0), egui::Sense::click_and_drag());
            let resp = resp.on_hover_cursor(egui::CursorIcon::ResizeVertical);

            if resp.double_clicked() {
                out.volume = 0.85;
                out.volume_changed = true;
                out.drag_committed = true;
                if is_muted {
                    out.toggle_mute = true;
                }
            } else if resp.dragged() {
                let delta = resp.drag_delta();
                let dv = (-delta.y + delta.x * 0.5) / 140.0;
                if dv.abs() > 0.0001 {
                    out.volume = (out.volume + dv).clamp(0.0, 1.0);
                    out.volume_changed = true;
                    if dv > 0.0 && is_muted && out.volume > 0.0 {
                        out.toggle_mute = true;
                    }
                }
            }
            if resp.drag_stopped() {
                out.drag_committed = true;
            }
            if resp.secondary_clicked() || resp.middle_clicked() {
                out.toggle_mute = true;
            }

            let level_col = if is_muted {
                p.accent_amber
            } else {
                accent_cyan()
            };
            if ui.is_rect_visible(rect) {
                let painter = ui.painter();
                let c = rect.center();
                let arc_r = 11.2_f32;
                let cap_r = 8.4_f32;
                let start_ang = 0.75 * std::f32::consts::PI; // 7 o'clock
                let sweep = 1.5 * std::f32::consts::PI; // 270 deg clockwise to 5 o'clock
                let segments = 18usize;

                let arc_pts = |end_frac: f32| -> Vec<egui::Pos2> {
                    let end_frac = end_frac.clamp(0.0, 1.0);
                    let segs = ((segments as f32 * end_frac).ceil() as usize).max(2);
                    (0..=segs)
                        .map(|s| {
                            let t = end_frac * (s as f32 / segs as f32);
                            let ang = start_ang + sweep * t;
                            egui::pos2(c.x + arc_r * ang.cos(), c.y + arc_r * ang.sin())
                        })
                        .collect()
                };

                let track_col = blend_color(p.border_subtle, p.text_muted, 0.3);
                painter.add(egui::Shape::line(
                    arc_pts(1.0),
                    Stroke::new(2.4_f32, track_col),
                ));

                if out.volume > 0.01 {
                    painter.add(egui::Shape::line(
                        arc_pts(out.volume),
                        Stroke::new(2.7_f32, level_col),
                    ));
                }

                let cap_fill = if resp.hovered() || resp.dragged() {
                    blend_color(p.bg_elevated, level_col, 0.16)
                } else {
                    p.bg_elevated
                };
                let rim_col = if resp.hovered() || resp.dragged() {
                    level_col
                } else {
                    p.border_subtle
                };
                painter.circle(c, cap_r, cap_fill, Stroke::new(1.1_f32, rim_col));

                let ptr_ang = start_ang + sweep * out.volume;
                let p_inner =
                    egui::pos2(c.x + 2.2 * ptr_ang.cos(), c.y + 2.2 * ptr_ang.sin());
                let p_outer =
                    egui::pos2(c.x + (cap_r - 1.4) * ptr_ang.cos(), c.y + (cap_r - 1.4) * ptr_ang.sin());
                painter.line_segment([p_inner, p_outer], Stroke::new(2.0_f32, level_col));
            }

            let pct_lbl = if is_muted {
                "MUTE".to_string()
            } else {
                format!("{pct_val}%")
            };
            let pct_col = if is_muted { p.accent_amber } else { text_muted() };
            let pct_resp = ui
                .allocate_ui_with_layout(
                    Vec2::new(38.0, 20.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(pct_lbl)
                                    .monospace()
                                    .size(11.0)
                                    .strong()
                                    .color(pct_col),
                            )
                            .selectable(false)
                            .sense(egui::Sense::click()),
                        )
                    },
                )
                .inner
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if pct_resp.clicked() {
                out.toggle_mute = true;
            }

            (resp, pct_resp)
        })
        .inner;

    if let Some((dy, fine_shift)) =
        consume_ctrl_wheel_delta(ui.ctx(), knob_resp.hovered() || pct_resp.hovered())
    {
        out.volume = compute_wheel_volume(out.volume, dy, fine_shift);
        out.volume_changed = true;
        out.drag_committed = true;
        if dy > 0.0 && is_muted && out.volume > 0.0 {
            out.toggle_mute = true;
        }
    }

    let _ = knob_resp.on_hover_text(tip.clone());
    let _ = pct_resp.on_hover_text(tip);

    out
}

#[derive(Debug, Clone, Copy)]
pub struct TableColumnSpec {
    pub fixed: bool,
    pub default_w: f32,
    pub min_w: f32,
    pub flex: f32,
}

#[derive(Clone, Default)]
struct AdaptiveTableState {
    sig: u64,
    last_usable_w: f32,
    just_reset: bool,
    user_widths: Vec<f32>,
    fitted_widths: Vec<f32>,
}

/// Computes per-column widths that fit `usable_w` while keeping user-selected column
/// widths as intact as possible, shedding space from high-flex columns first when shrinking.
pub fn fit_column_widths(
    specs: &[TableColumnSpec],
    user_widths: &[f32],
    usable_w: f32,
) -> Vec<f32> {
    if specs.is_empty() {
        return Vec::new();
    }
    let mut w: Vec<f32> = specs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if s.fixed {
                s.default_w
            } else {
                user_widths.get(i).copied().unwrap_or(s.default_w).max(s.min_w)
            }
        })
        .collect();

    let total: f32 = w.iter().sum();
    let delta = usable_w - total;

    if delta > 0.5 {
        let weight_sum: f32 = specs
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.fixed)
            .map(|(i, s)| {
                let ratio = (w[i] / s.default_w.max(1.0)).clamp(0.4, 3.0);
                s.flex.max(0.1) * (0.5 + 0.5 * ratio)
            })
            .sum();
        if weight_sum > 1e-4 {
            for (i, s) in specs.iter().enumerate() {
                if !s.fixed {
                    let ratio = (w[i] / s.default_w.max(1.0)).clamp(0.4, 3.0);
                    let weight = s.flex.max(0.1) * (0.5 + 0.5 * ratio);
                    w[i] += delta * (weight / weight_sum);
                }
            }
        }
    } else if delta < -0.5 {
        let mut need = -delta;

        // Stage 1: shed up to 75% of slack from primary high-flex columns (e.g. Track/Evidence)
        let hi_slack: f32 = specs
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.fixed && s.flex >= 2.0)
            .map(|(i, s)| (w[i] - s.min_w).max(0.0) * 0.75)
            .sum();
        if hi_slack > 0.5 {
            let take = need.min(hi_slack);
            for (i, s) in specs.iter().enumerate() {
                if !s.fixed && s.flex >= 2.0 {
                    let s_i = (w[i] - s.min_w).max(0.0) * 0.75;
                    if s_i > 0.0 {
                        w[i] -= take * (s_i / hi_slack);
                    }
                }
            }
            need -= take;
        }

        // Stage 2: distribute remaining shrinkage proportionally across all resizable slack
        for _ in 0..4 {
            if need <= 0.5 {
                break;
            }
            let total_slack: f32 = specs
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.fixed)
                .map(|(i, s)| (w[i] - s.min_w).max(0.0))
                .sum();
            if total_slack <= 0.5 {
                break;
            }
            let take = need.min(total_slack);
            for (i, s) in specs.iter().enumerate() {
                if !s.fixed {
                    let slack = (w[i] - s.min_w).max(0.0);
                    if slack > 0.0 {
                        w[i] -= take * (slack / total_slack);
                    }
                }
            }
            need -= take;
        }
    }

    for (i, s) in specs.iter().enumerate() {
        if !s.fixed {
            w[i] = w[i].max(s.min_w);
        }
    }
    w
}

fn hash_table_key(id_salt: impl Hash, sig: u64) -> egui::Id {
    let mut h = DefaultHasher::new();
    id_salt.hash(&mut h);
    sig.hash(&mut h);
    egui::Id::new(("adaptive_table_state", h.finish()))
}

pub fn adaptive_table_prepare(
    ui: &Ui,
    id_salt: impl Hash,
    sig: u64,
    specs: &[TableColumnSpec],
    avail_w: f32,
) -> (Vec<f32>, bool) {
    let id = hash_table_key(id_salt, sig);
    let col_count = specs.len();
    let overhead = ui.spacing().scroll.allocated_width()
        + (col_count.saturating_sub(1) as f32) * ui.spacing().item_spacing.x
        + 6.0;
    let usable_w = (avail_w - overhead).max(120.0);

    let mut st = ui
        .data(|d| d.get_temp::<AdaptiveTableState>(id))
        .unwrap_or_default();

    let need_reinit = st.sig != sig || st.user_widths.len() != specs.len();
    let width_changed = (usable_w - st.last_usable_w).abs() > 2.0;

    if need_reinit {
        st.sig = sig;
        st.user_widths = specs.iter().map(|s| s.default_w.max(s.min_w)).collect();
        st.fitted_widths = fit_column_widths(specs, &st.user_widths, usable_w);
        st.last_usable_w = usable_w;
        st.just_reset = true;
        ui.data_mut(|d| d.insert_temp(id, st.clone()));
        return (st.fitted_widths, true);
    }

    if width_changed {
        st.fitted_widths = fit_column_widths(specs, &st.user_widths, usable_w);
        st.last_usable_w = usable_w;
        st.just_reset = true;
        ui.data_mut(|d| d.insert_temp(id, st.clone()));
        return (st.fitted_widths, true);
    }

    (st.fitted_widths, false)
}

pub fn adaptive_table_record_widths(
    ui: &Ui,
    id_salt: impl Hash,
    sig: u64,
    specs: &[TableColumnSpec],
    actual_widths: &[f32],
    was_reset: bool,
) {
    if was_reset || actual_widths.len() != specs.len() {
        return;
    }
    let id = hash_table_key(id_salt, sig);
    ui.data_mut(|d| {
        if let Some(mut st) = d.get_temp::<AdaptiveTableState>(id) {
            if st.just_reset {
                // Settle post-reset rounding without treating initial sizing as a manual drag
                st.fitted_widths = actual_widths.to_vec();
                st.just_reset = false;
                d.insert_temp(id, st);
                return;
            }
            let mut changed = false;
            for (i, s) in specs.iter().enumerate() {
                if s.fixed {
                    continue;
                }
                let prev_fitted = st.fitted_widths.get(i).copied().unwrap_or(s.default_w);
                let actual = actual_widths[i].max(s.min_w);
                if (actual - prev_fitted).abs() > 0.75 {
                    if i < st.user_widths.len() {
                        st.user_widths[i] = actual;
                    }
                    if i < st.fitted_widths.len() {
                        st.fitted_widths[i] = actual;
                    }
                    changed = true;
                }
            }
            if changed {
                d.insert_temp(id, st);
            }
        }
    });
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
                (avail - left_w - mem.right_w - spacing_x).max(0.0)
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
    let primary = accent_cyan();
    let edit_id = ui.make_persistent_id(id_salt);
    let had_focus = ui.memory(|m| m.has_focus(edit_id));
    let active = had_focus || !query.is_empty();
    let stroke_color = if had_focus {
        primary
    } else if active {
        Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 200)
    } else {
        Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 145)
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
                ui.label(RichText::new("🔍").size(14.0).color(primary));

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

            // Navigation tab icons: verify active fill text contrast and inactive icon graphical contrast across all 8 themes
            for icon in NavTabIcon::ALL {
                let nav = nav_tab_colors_for(p, icon);
                let inactive_c = contrast_ratio(nav.inactive_fg, p.bg_elevated);
                assert!(
                    inactive_c >= 3.0,
                    "Theme {theme:?} nav {icon:?} inactive contrast {inactive_c:.2} < 3.0"
                );
                let sel_fg = best_text_on_fill(nav.selected_fill);
                let sel_c = contrast_ratio(sel_fg, nav.selected_fill);
                assert!(
                    sel_c >= 4.5,
                    "Theme {theme:?} nav {icon:?} selected contrast {sel_c:.2} < 4.5"
                );
            }

            // Custom button accent presets and extreme custom RGBs across all 8 themes
            let custom_cases = [
                [0, 0, 0],
                [255, 255, 255],
                [255, 255, 0],
                [10, 16, 64],
                [128, 128, 128],
                [0, 255, 0],
            ];
            for &preset in ButtonAccentPreset::ALL {
                let iter_customs: &[[u8; 3]] = if preset == ButtonAccentPreset::Custom {
                    &custom_cases
                } else {
                    &[[148, 163, 184]]
                };
                for &rgb in iter_customs {
                    let resolved = resolve_button_accent(p, preset, rgb);
                    let c_surf = contrast_ratio(resolved, p.bg_surface);
                    let c_elev = contrast_ratio(resolved, p.bg_elevated);
                    let min_elev = if preset == ButtonAccentPreset::ThemeDefault {
                        4.0
                    } else {
                        4.5
                    };
                    assert!(
                        c_surf >= 4.5 && c_elev >= min_elev,
                        "Theme {theme:?} preset {preset:?} rgb {rgb:?} contrast surf={c_surf:.2} elev={c_elev:.2} < 4.5"
                    );
                    let btn_fg = best_text_on_fill(resolved);
                    let c_btn = contrast_ratio(btn_fg, resolved);
                    assert!(
                        c_btn >= 4.5,
                        "Theme {theme:?} preset {preset:?} rgb {rgb:?} button text contrast {c_btn:.2} < 4.5"
                    );
                    let (pill_fill, _pill_border, pill_text) = status_pill_colors(p, resolved);
                    assert_eq!(pill_fill.a(), 255);
                    let c_pill = contrast_ratio(pill_text, pill_fill);
                    assert!(
                        c_pill >= 4.5,
                        "Theme {theme:?} preset {preset:?} rgb {rgb:?} pill contrast {c_pill:.2} < 4.5"
                    );
                }
            }
        }
    }

    #[test]
    fn adaptive_table_widths_auto_fit_and_preserve_user_drag() {
        let specs = [
            TableColumnSpec {
                fixed: true,
                default_w: 28.0,
                min_w: 28.0,
                flex: 0.0,
            },
            TableColumnSpec {
                fixed: false,
                default_w: 340.0,
                min_w: 200.0,
                flex: 4.0,
            },
            TableColumnSpec {
                fixed: false,
                default_w: 120.0,
                min_w: 80.0,
                flex: 1.0,
            },
            TableColumnSpec {
                fixed: false,
                default_w: 180.0,
                min_w: 140.0,
                flex: 0.5,
            },
        ];

        // 1. Widening viewport distributes extra room primarily to high-flex Track column
        let wide = fit_column_widths(&specs, &[28.0, 340.0, 120.0, 180.0], 900.0);
        assert!((wide.iter().sum::<f32>() - 900.0).abs() < 1.0);
        assert_eq!(wide[0], 28.0);
        assert!(wide[1] > 480.0);

        // 2. User manually drags column 2 wider (200px) -> narrowing sheds high-flex Track first, preserving Genre
        let user_custom = [28.0, 340.0, 200.0, 180.0];
        let shrunk = fit_column_widths(&specs, &user_custom, 620.0);
        assert!((shrunk.iter().sum::<f32>() - 620.0).abs() < 1.0);
        assert!(shrunk[2] > 170.0, "expected user-widened column preserved, got {}", shrunk[2]);
        assert!(shrunk[1] >= 200.0);

        // 3. Very narrow viewport clamps safely at min_w
        let cramped = fit_column_widths(&specs, &user_custom, 300.0);
        assert_eq!(cramped[0], 28.0);
        assert!((cramped[1] - 200.0).abs() < 0.01);
        assert!((cramped[2] - 80.0).abs() < 0.01);
        assert!((cramped[3] - 140.0).abs() < 0.01);
    }

    #[test]
    fn list_text_size_clamping_and_row_heights_scale_safely() {
        set_list_text_size(13.0);
        assert_eq!(list_text_size(), 13.0);
        assert_eq!(list_text_secondary_size(), 11.5);
        assert_eq!(list_header_height(), 24.0);
        assert!(list_row_height(28.0) >= 28.0);
        assert!(list_two_line_row_height(30.0) >= 34.5);

        set_list_text_size(25.0);
        assert_eq!(list_text_size(), 20.0);
        assert!(list_row_height(28.0) > 40.0);

        set_list_text_size(4.0);
        assert_eq!(list_text_size(), 10.0);
        assert_eq!(list_text_secondary_size(), 9.5);

        set_list_text_size(f32::NAN);
        assert_eq!(list_text_size(), 13.0);
    }

    #[test]
    fn wheel_scrub_and_volume_helpers_compute_expected_steps_and_consume_ctrl_wheel() {
        // Playbar scrub math: ~4.5% per notch (clamped 5..20s), 1.5s when Shift held
        assert!((compute_wheel_scrub_secs(30.0, 200.0, 40.0, false) - 39.0).abs() < 0.01);
        assert!((compute_wheel_scrub_secs(30.0, 200.0, -40.0, false) - 21.0).abs() < 0.01);
        assert!((compute_wheel_scrub_secs(30.0, 200.0, 40.0, true) - 31.5).abs() < 0.01);
        assert_eq!(compute_wheel_scrub_secs(2.0, 200.0, -80.0, false), 0.0);
        assert_eq!(compute_wheel_scrub_secs(195.0, 200.0, 80.0, false), 200.0);

        // Volume wheel math: 5% normal, 2% with Shift, clamped 0..1
        assert!((compute_wheel_volume(0.50, 40.0, false) - 0.55).abs() < 0.001);
        assert!((compute_wheel_volume(0.50, -40.0, false) - 0.45).abs() < 0.001);
        assert!((compute_wheel_volume(0.50, 40.0, true) - 0.52).abs() < 0.001);
        assert_eq!(compute_wheel_volume(0.98, 80.0, false), 1.0);
        assert_eq!(compute_wheel_volume(0.02, -80.0, false), 0.0);

        // Headless egui test: Ctrl+MouseWheel over playbar & volume knob scrubs/adjusts and consumes scroll
        let ctx = egui::Context::default();
        let mut playbar_rect = egui::Rect::NOTHING;
        let mut knob_rect = egui::Rect::NOTHING;
        let mut pos_secs = 40.0_f64;
        let mut vol = 0.50_f32;

        // Frame 0: warm up layout to capture control rects
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 200.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let r1 = ui.scope(|ui| {
                        let _ = render_playhead_scrubber(ui, 200.0, 22.0, &mut pos_secs, 200.0, None);
                    });
                    playbar_rect = r1.response.rect;
                    let r2 = ui.scope(|ui| {
                        let _ = render_volume_knob(ui, vol, false);
                    });
                    knob_rect = r2.response.rect;
                });
            },
        );
        assert!(playbar_rect.width() >= 200.0);
        assert!(knob_rect.width() >= 28.0);

        // Frame 1: Ctrl+Wheel forward over playbar (consistent ui.scope IDs across frames)
        let mut playbar_committed = false;
        let mut leftover_scroll = 999.0_f32;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 200.0))),
                modifiers: egui::Modifiers::CTRL,
                events: vec![
                    egui::Event::PointerMoved(playbar_rect.center()),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::vec2(0.0, 1.0),
                        modifiers: egui::Modifiers::CTRL,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                restore_ctrl_wheel_zoom_flag(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.scope(|ui| {
                        let (_, committed, _) =
                            render_playhead_scrubber(ui, 200.0, 22.0, &mut pos_secs, 200.0, None);
                        playbar_committed = committed;
                    });
                    ui.scope(|ui| {
                        let _ = render_volume_knob(ui, vol, false);
                    });
                    leftover_scroll = ui.ctx().input(|i| i.raw_scroll_delta.y);
                });
            },
        );
        assert!(playbar_committed);
        assert!((pos_secs - 49.0).abs() < 0.01, "expected 49s, got {pos_secs}");
        assert_eq!(leftover_scroll, 0.0);
        assert_eq!(ctx.zoom_factor(), 1.0);

        // Frame 2: Ctrl+Wheel up over Master Volume knob
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 200.0))),
                modifiers: egui::Modifiers::CTRL,
                events: vec![
                    egui::Event::PointerMoved(knob_rect.left_center() + egui::vec2(10.0, 0.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::vec2(0.0, 1.0),
                        modifiers: egui::Modifiers::CTRL,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                restore_ctrl_wheel_zoom_flag(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.scope(|ui| {
                        let _ =
                            render_playhead_scrubber(ui, 200.0, 22.0, &mut pos_secs, 200.0, None);
                    });
                    ui.scope(|ui| {
                        let knob_out = render_volume_knob(ui, vol, false);
                        if knob_out.volume_changed {
                            vol = knob_out.volume;
                        }
                    });
                    leftover_scroll = ui.ctx().input(|i| i.raw_scroll_delta.y);
                });
            },
        );
        assert!((vol - 0.55).abs() < 0.001, "expected 0.55, got {vol}");
        assert_eq!(leftover_scroll, 0.0);
        assert_eq!(ctx.zoom_factor(), 1.0);
    }
}
