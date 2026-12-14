use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use egui::{Align2, Color32, FontId, Margin, Pos2, Rect, RichText, Rounding, ScrollArea, Sense, Stroke, Ui, Vec2};
use muz_core::{
    camelot_compatibility, find_sonic_neighbors, parse_camelot_key, AppConfig, CamelotKey,
    EngineCommand, EngineHandle, GenreCount, KeyMatchLevel, PlaylistSummary, SonicFeatures,
    SonicMapPoint,
};

use crate::audio::{
    render_inline_scrubber, shift_digit_seek_fraction, AudioPlayer, PlaybackQueueItem,
    PlaybackSource,
};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_orange, accent_purple,
    accent_red, bg_elevated, bg_surface, border_subtle, compact_vector_toggle_button,
    context_menu_frame, list_text_secondary_size, list_text_size, palette, prominent_search_bar,
    responsive_split_bar, status_pill, text_muted, text_on_accent, text_on_primary_accent,
    text_primary, tint_surface, toolbar_wrapped, UiIcon,
};
use crate::views::dashboard::open_in_explorer;
use crate::views::genre_ui::genre_color;
use crate::views::library::{
    collect_all_genres, filter_genres_by_query, render_shared_tag_editor_modal, TagEditorState,
};
use crate::views::playlist::start_track_drag;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapLens {
    #[default]
    SonicGalaxy,
    SoundAxes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoundAxis {
    #[default]
    OrganicVsElectronic,
    EnergyLoudness,
    SubBassWeight,
    KickPunch,
    AirShimmer,
    HarmonicBrightness,
    Bpm,
}

impl SoundAxis {
    pub const ALL: &'static [SoundAxis] = &[
        SoundAxis::OrganicVsElectronic,
        SoundAxis::EnergyLoudness,
        SoundAxis::SubBassWeight,
        SoundAxis::KickPunch,
        SoundAxis::AirShimmer,
        SoundAxis::HarmonicBrightness,
        SoundAxis::Bpm,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::OrganicVsElectronic => "Organic <-> Electronic",
            Self::EnergyLoudness => "Gentle <-> Loud / Energy",
            Self::SubBassWeight => "Sub-Bass (20-80 Hz)",
            Self::KickPunch => "Kick / Transient Punch",
            Self::AirShimmer => "Air & Shimmer (6.5k+ Hz)",
            Self::HarmonicBrightness => "Minor / Dark <-> Major / Bright",
            Self::Bpm => "Tempo (BPM)",
        }
    }

    pub fn endpoints(self) -> (&'static str, &'static str) {
        match self {
            Self::OrganicVsElectronic => ("Organic / Acoustic", "Electronic / Dense"),
            Self::EnergyLoudness => ("Gentle / Quiet", "Loud / Intense"),
            Self::SubBassWeight => ("Light Sub", "Heavy Sub-Bass"),
            Self::KickPunch => ("Smooth / Pad", "Hard Kick Punch"),
            Self::AirShimmer => ("Warm / Dark Top", "Airy / Shimmery"),
            Self::HarmonicBrightness => ("Dark / Minor", "Bright / Major"),
            Self::Bpm => ("70 BPM", "180 BPM"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapColorMode {
    #[default]
    SonicEnergy,
    Genre,
    BpmHeatmap,
    KeyMatch,
}

impl MapColorMode {
    pub const ALL: &'static [MapColorMode] = &[
        MapColorMode::SonicEnergy,
        MapColorMode::Genre,
        MapColorMode::BpmHeatmap,
        MapColorMode::KeyMatch,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SonicEnergy => "Sonic Energy",
            Self::Genre => "Genre",
            Self::BpmHeatmap => "BPM Heatmap",
            Self::KeyMatch => "Key Match",
        }
    }
}

pub struct SonicMapContextMenu {
    pub pos: Pos2,
    pub target_ids: Vec<i64>,
    pub primary_track_id: i64,
    pub primary_label: String,
    pub primary_path: String,
    pub primary_duration: Option<f64>,
    pub genre_input: String,
    pub genre_highlighted_idx: usize,
    pub playlist_picker_open: bool,
    pub playlist_search: String,
    pub playlist_search_just_opened: bool,
    pub just_opened: bool,
}

pub struct SonicMapViewState {
    pub lens: MapLens,
    pub x_axis: SoundAxis,
    pub y_axis: SoundAxis,
    pub color_mode: MapColorMode,
    pub use_neural_fusion: bool,
    pub zoom: f32,
    pub pan: Vec2,
    pub show_genre_labels: bool,
    pub hover_audition: bool,
    pub hover_candidate: Option<(i64, Instant)>,
    pub focused_track_id: Option<i64>,
    pub pending_autoplay_focus_id: Option<i64>,
    pub cached_neighbors: Vec<(usize, f32)>,
    pub cached_neighbors_for: Option<i64>,
    pub lasso_screen_pts: Vec<Pos2>,
    pub lasso_active: bool,
    pub lasso_selected_ids: Vec<i64>,
    pub search: String,
    pub focus_search_requested: bool,
    pub genre_filter: Option<String>,
    pub bpm_window: Option<f32>,
    pub key_match_only: bool,
    pub context_menu: Option<SonicMapContextMenu>,
    pub confirm_permanent_ids: Option<Vec<i64>>,
    pub tag_editor: Option<TagEditorState>,
    pub toast: Option<(String, Instant)>,
    pub dot_drag_active: bool,
    pub show_playlist_overlay: bool,
    pub show_playlist_journey: bool,
    pub playlist_only_filter: bool,
}

impl Default for SonicMapViewState {
    fn default() -> Self {
        Self {
            lens: MapLens::SonicGalaxy,
            x_axis: SoundAxis::OrganicVsElectronic,
            y_axis: SoundAxis::EnergyLoudness,
            color_mode: MapColorMode::SonicEnergy,
            use_neural_fusion: false,
            zoom: 1.0,
            pan: Vec2::ZERO,
            show_genre_labels: true,
            hover_audition: false,
            hover_candidate: None,
            focused_track_id: None,
            pending_autoplay_focus_id: None,
            cached_neighbors: Vec::new(),
            cached_neighbors_for: None,
            lasso_screen_pts: Vec::new(),
            lasso_active: false,
            lasso_selected_ids: Vec::new(),
            search: String::new(),
            focus_search_requested: false,
            genre_filter: None,
            bpm_window: None,
            key_match_only: false,
            context_menu: None,
            confirm_permanent_ids: None,
            tag_editor: None,
            toast: None,
            dot_drag_active: false,
            show_playlist_overlay: true,
            show_playlist_journey: true,
            playlist_only_filter: false,
        }
    }
}

impl SonicMapViewState {
    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }
}

#[derive(Default)]
pub struct SonicMapOutcome {
    pub add_to_current_playlist_ids: Vec<i64>,
    pub open_playlist_panel: bool,
    pub add_to_existing_playlist: Option<(i64, String, Vec<i64>)>,
    pub create_playlist_with_tracks: Option<(String, Vec<i64>)>,
    pub analyze_genre_track_ids: Vec<i64>,
    pub analyze_ai_track_ids: Vec<i64>,
    pub edit_tags_track_ids: Vec<i64>,
    pub locate_in_library: Option<String>,
    pub toggle_playlist_panel: bool,
    pub config_changed: bool,
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t).round() as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t).round() as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t).round() as u8,
    )
}

/// Perceptual Sonic Energy gradient:
/// Gentle/organic/downtempo -> indigo/violet;
/// Airy/bright melodic -> sky/cyan;
/// Warm groovy mid-energy -> lime/amber/gold;
/// Loud bassy punchy club tracks -> orange/crimson red.
pub fn sonic_energy_color(f: &SonicFeatures, is_light: bool) -> Color32 {
    let intensity = (0.36 * f.energy
        + 0.30 * f.sub_bass
        + 0.22 * f.kick_punch
        + 0.12 * (1.0 - f.organic_score))
        .clamp(0.0, 1.0);

    // Stops tuned for visibility against both dark canvas and light-mode paper canvas
    let indigo = if is_light { [79, 70, 229] } else { [104, 108, 246] };
    let violet = if is_light { [109, 40, 217] } else { [167, 139, 250] };
    let cyan = if is_light { [2, 132, 199] } else { [34, 211, 238] };
    let emerald = if is_light { [5, 150, 105] } else { [52, 211, 153] };
    let amber = if is_light { [217, 119, 6] } else { [251, 191, 36] };
    let orange = if is_light { [234, 88, 12] } else { [251, 132, 52] };
    let crimson = if is_light { [210, 28, 38] } else { [248, 82, 92] };

    if intensity < 0.28 {
        let local_t = intensity / 0.28;
        let base = lerp_rgb(indigo, violet, local_t);
        if f.air_shimmer > 0.52 {
            let airy_t = ((f.air_shimmer - 0.52) * 1.4).clamp(0.0, 0.65);
            lerp_rgb([base.r(), base.g(), base.b()], cyan, airy_t)
        } else {
            base
        }
    } else if intensity < 0.52 {
        let local_t = (intensity - 0.28) / 0.24;
        let mid_col = if f.air_shimmer >= 0.45 || f.harmonic_brightness >= 0.55 {
            cyan
        } else {
            emerald
        };
        lerp_rgb(violet, mid_col, local_t)
    } else if intensity < 0.74 {
        let local_t = (intensity - 0.52) / 0.22;
        let start_col = if f.air_shimmer >= 0.45 || f.harmonic_brightness >= 0.55 {
            cyan
        } else {
            emerald
        };
        lerp_rgb(start_col, amber, local_t)
    } else if intensity < 0.88 {
        let local_t = (intensity - 0.74) / 0.14;
        lerp_rgb(amber, orange, local_t)
    } else {
        let local_t = (intensity - 0.88) / 0.12;
        lerp_rgb(orange, crimson, local_t)
    }
}

pub fn bpm_heatmap_color(bpm: Option<f64>, is_light: bool) -> Color32 {
    let Some(b) = bpm.filter(|v| v.is_finite() && *v > 0.0) else {
        return if is_light {
            Color32::from_rgb(138, 146, 160)
        } else {
            Color32::from_rgb(110, 120, 138)
        };
    };
    let t = ((b as f32 - 80.0) / 95.0).clamp(0.0, 1.0);
    let indigo = if is_light { [79, 70, 229] } else { [99, 102, 241] };
    let cyan = if is_light { [2, 132, 199] } else { [34, 211, 238] };
    let green = if is_light { [22, 163, 74] } else { [74, 222, 128] };
    let amber = if is_light { [217, 119, 6] } else { [251, 191, 36] };
    let red = if is_light { [220, 38, 38] } else { [248, 88, 96] };

    if t < 0.25 {
        lerp_rgb(indigo, cyan, t / 0.25)
    } else if t < 0.52 {
        lerp_rgb(cyan, green, (t - 0.25) / 0.27)
    } else if t < 0.78 {
        lerp_rgb(green, amber, (t - 0.52) / 0.26)
    } else {
        lerp_rgb(amber, red, (t - 0.78) / 0.22)
    }
}

pub fn key_match_color(
    ref_key: Option<CamelotKey>,
    candidate: Option<CamelotKey>,
    is_light: bool,
) -> Color32 {
    match (ref_key, candidate) {
        (None, Some(c)) => {
            // Wheel rainbow tint when no reference track is focused
            let hue_idx = ((c.number.saturating_sub(1)) as f32 / 12.0).clamp(0.0, 1.0);
            let cyan = if is_light { [14, 116, 144] } else { [56, 189, 248] };
            let violet = if is_light { [109, 40, 217] } else { [167, 139, 250] };
            let amber = if is_light { [180, 83, 9] } else { [251, 191, 36] };
            if hue_idx < 0.5 {
                lerp_rgb(cyan, violet, hue_idx * 2.0)
            } else {
                lerp_rgb(violet, amber, (hue_idx - 0.5) * 2.0)
            }
        }
        (Some(rk), Some(ck)) => match camelot_compatibility(rk, ck) {
            KeyMatchLevel::Exact => {
                if is_light {
                    Color32::from_rgb(4, 140, 88)
                } else {
                    Color32::from_rgb(52, 232, 162)
                }
            }
            KeyMatchLevel::Adjacent => {
                if is_light {
                    Color32::from_rgb(14, 132, 196)
                } else {
                    Color32::from_rgb(56, 212, 248)
                }
            }
            KeyMatchLevel::EnergyBoost => {
                if is_light {
                    Color32::from_rgb(202, 102, 12)
                } else {
                    Color32::from_rgb(251, 191, 36)
                }
            }
            KeyMatchLevel::Clash => {
                if is_light {
                    Color32::from_rgb(168, 174, 184)
                } else {
                    Color32::from_rgb(76, 84, 100)
                }
            }
        },
        (_, None) => {
            if is_light {
                Color32::from_rgb(168, 174, 184)
            } else {
                Color32::from_rgb(76, 84, 100)
            }
        }
    }
}

pub fn axis_value(pt: &SonicMapPoint, axis: SoundAxis) -> f32 {
    let unit = match axis {
        SoundAxis::OrganicVsElectronic => (1.0 - pt.features.organic_score).clamp(0.0, 1.0),
        SoundAxis::EnergyLoudness => pt.features.energy.clamp(0.0, 1.0),
        SoundAxis::SubBassWeight => pt.features.sub_bass.clamp(0.0, 1.0),
        SoundAxis::KickPunch => pt.features.kick_punch.clamp(0.0, 1.0),
        SoundAxis::AirShimmer => pt.features.air_shimmer.clamp(0.0, 1.0),
        SoundAxis::HarmonicBrightness => pt.features.harmonic_brightness.clamp(0.0, 1.0),
        SoundAxis::Bpm => pt
            .bpm
            .map(|b| ((b as f32 - 70.0) / 110.0).clamp(0.0, 1.0))
            .unwrap_or(0.5),
    };
    (unit * 2.0 - 1.0) * 0.90
}

pub fn point_in_polygon(pt: Pos2, poly: &[Pos2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[j];
        let crosses = (a.y > pt.y) != (b.y > pt.y);
        if crosses {
            let denom = (b.y - a.y).abs().max(1e-6) * (b.y - a.y).signum();
            let intersect_x = (b.x - a.x) * (pt.y - a.y) / denom + a.x;
            if pt.x < intersect_x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn world_to_screen(wx: f32, wy: f32, rect: Rect, zoom: f32, pan: Vec2) -> Pos2 {
    let half_w = rect.width() * 0.46 * zoom;
    let half_h = rect.height() * 0.46 * zoom;
    let cx = rect.center().x + pan.x;
    let cy = rect.center().y + pan.y;
    Pos2::new(cx + wx * half_w, cy - wy * half_h)
}

fn display_title(pt: &SonicMapPoint) -> String {
    match (&pt.artist, &pt.title) {
        (Some(a), Some(t)) if !a.trim().is_empty() && !t.trim().is_empty() => {
            format!("{} - {}", a.trim(), t.trim())
        }
        (_, Some(t)) if !t.trim().is_empty() => t.trim().to_string(),
        _ => pt.file_name.clone(),
    }
}

fn render_dna_bar(ui: &mut Ui, label: &str, value: f32, color: Color32) {
    let v = value.clamp(0.0, 1.0);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(112.0, 16.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(RichText::new(label).size(11.5).color(text_muted()));
            },
        );
        let desired_w = (ui.available_width() - 38.0).max(40.0);
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(desired_w, 8.0), Sense::hover());
        ui.painter()
            .rect_filled(bar_rect, Rounding::same(4.0), bg_elevated());
        let fill_rect = Rect::from_min_size(
            bar_rect.min,
            Vec2::new((bar_rect.width() * v).max(2.0), bar_rect.height()),
        );
        ui.painter()
            .rect_filled(fill_rect, Rounding::same(4.0), color);
        ui.label(
            RichText::new(format!("{:.0}%", v * 100.0))
                .size(11.0)
                .color(text_primary()),
        );
    });
}

#[allow(clippy::too_many_arguments)]
pub fn render_sonic_map(
    ui: &mut Ui,
    config: &mut AppConfig,
    points: &[SonicMapPoint],
    coverage: (usize, usize),
    library_genres: &[GenreCount],
    playlists: &[PlaylistSummary],
    active_playlist_name: &str,
    active_playlist_track_ids: &[i64],
    active_playlist_color: Color32,
    regene_model_installed: bool,
    playlist_panel_open: bool,
    is_building: bool,
    state: &mut SonicMapViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> SonicMapOutcome {
    let mut outcome = SonicMapOutcome::default();
    let p = palette();
    let is_light = p.is_light;

    // 1. Header & Control Bar
    egui::Frame::none()
        .fill(bg_surface())
        .stroke(Stroke::new(1.0_f32, border_subtle()))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().max(0.0));
            let neural_on = state.use_neural_fusion && regene_model_installed;
            responsive_split_bar(
                ui,
                "sonic_map_header_top",
                640.0,
                |ui| {
                    ui.label(
                        RichText::new("Interactive Sonic Map")
                            .size(16.0)
                            .strong()
                            .color(text_primary()),
                    );
                    let cov_text = format!("Mapped: {} / {} tracks", coverage.0, coverage.1);
                    let cov_col = if coverage.1 > 0 && coverage.0 == coverage.1 {
                        accent_emerald()
                    } else if coverage.0 > 0 {
                        accent_cyan()
                    } else {
                        accent_amber()
                    };
                    status_pill(ui, &cov_text, cov_col);

                    if neural_on {
                        status_pill(ui, "Neural Subculture ON", accent_purple());
                    }
                },
                |ui| {
                    let mut use_neural = state.use_neural_fusion && regene_model_installed;
                    let chk_resp = ui
                        .add_enabled(
                            regene_model_installed && !is_building,
                            egui::Checkbox::new(&mut use_neural, "Neural Subculture"),
                        )
                        .on_hover_text(if regene_model_installed {
                            "Blend Discogs-EffNet400 subculture embeddings with Elemental Audio DNA"
                        } else {
                            "Fast offline Elemental DSP works right away. Download Discogs-EffNet400 in Re-genre Lab to enable neural subculture fusion."
                        });
                    if chk_resp.changed() {
                        state.use_neural_fusion = use_neural;
                    }

                    let build_btn_lbl = if is_building {
                        "Building Map..."
                    } else if coverage.0 == 0 {
                        "Build Sonic Map"
                    } else {
                        "Update New Tracks"
                    };
                    if ui
                        .add_enabled(
                            !is_building && coverage.1 > 0,
                            egui::Button::new(
                                RichText::new(build_btn_lbl)
                                    .strong()
                                    .color(text_on_primary_accent()),
                            )
                            .fill(accent_cyan()),
                        )
                        .clicked()
                    {
                        engine.send(EngineCommand::RunSonicMapAnalysis {
                            force_reanalyze: false,
                            use_neural_fusion: use_neural,
                        });
                    }

                    if coverage.0 > 0
                        && ui
                            .add_enabled(!is_building, egui::Button::new("Rebuild All"))
                            .on_hover_text("Re-extract features and recompute 2D galaxy layout")
                            .clicked()
                    {
                        engine.send(EngineCommand::RunSonicMapAnalysis {
                            force_reanalyze: true,
                            use_neural_fusion: use_neural,
                        });
                    }

                    if compact_vector_toggle_button(
                        ui,
                        playlist_panel_open,
                        UiIcon::Headphones,
                        accent_cyan(),
                    )
                    .on_hover_text(if playlist_panel_open {
                        "Hide Set Builder"
                    } else {
                        "Open Set Builder"
                    })
                    .clicked()
                    {
                        outcome.toggle_playlist_panel = true;
                    }
                },
            );

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            toolbar_wrapped(ui, |ui| {
                ui.label(RichText::new("Lens:").size(12.0).color(text_muted()));
                if ui
                    .selectable_label(state.lens == MapLens::SonicGalaxy, "Sonic Galaxy")
                    .clicked()
                {
                    state.lens = MapLens::SonicGalaxy;
                }
                if ui
                    .selectable_label(state.lens == MapLens::SoundAxes, "Sound Axes")
                    .clicked()
                {
                    state.lens = MapLens::SoundAxes;
                }

                if state.lens == MapLens::SoundAxes {
                    egui::ComboBox::from_id_salt("sonic_x_axis")
                        .width(165.0)
                        .selected_text(format!("X: {}", state.x_axis.label()))
                        .show_ui(ui, |ui| {
                            for &ax in SoundAxis::ALL {
                                ui.selectable_value(&mut state.x_axis, ax, ax.label());
                            }
                        });
                    egui::ComboBox::from_id_salt("sonic_y_axis")
                        .width(165.0)
                        .selected_text(format!("Y: {}", state.y_axis.label()))
                        .show_ui(ui, |ui| {
                            for &ax in SoundAxis::ALL {
                                ui.selectable_value(&mut state.y_axis, ax, ax.label());
                            }
                        });
                }

                ui.separator();
                ui.label(RichText::new("Color:").size(12.0).color(text_muted()));
                for &cm in MapColorMode::ALL {
                    if ui
                        .selectable_label(state.color_mode == cm, cm.label())
                        .clicked()
                    {
                        state.color_mode = cm;
                    }
                }

                ui.separator();
                let nd_pct = config.needle_drop_percent.clamp(5, 80);
                ui.checkbox(&mut state.hover_audition, "Hover Audition")
                    .on_hover_text(if config.sonic_map_needle_drop {
                        format!(
                            "Automatically preview tracks at {nd_pct}% into the track as you glide over dots"
                        )
                    } else {
                        "Automatically preview tracks from the start as you glide over dots"
                            .to_string()
                    });
                if ui
                    .checkbox(&mut config.sonic_map_needle_drop, format!("{nd_pct}% Drop"))
                    .on_hover_text(format!(
                        "Jump to {nd_pct}% into tracks > 20s when previewing on Sound Map (independent from Library; % set in Settings)"
                    ))
                    .changed()
                {
                    outcome.config_changed = true;
                }
                if ui
                    .checkbox(&mut config.continuous_autoplay, "Auto-play Next")
                    .on_hover_text(
                        "Automatically play the next Sonic Neighbor from 0:00 when the current track finishes",
                    )
                    .changed()
                {
                    outcome.config_changed = true;
                }
                if state.lens == MapLens::SonicGalaxy {
                    ui.checkbox(&mut state.show_genre_labels, "Genre Labels");
                }
                if !active_playlist_track_ids.is_empty() {
                    ui.separator();
                    let set_lbl = format!(
                        "Set Overlay ({})",
                        active_playlist_track_ids.len()
                    );
                    if ui
                        .selectable_label(
                            state.show_playlist_overlay,
                            RichText::new(set_lbl).strong().color(active_playlist_color),
                        )
                        .on_hover_text(format!(
                            "Highlight tracks from active set \"{active_playlist_name}\" on the map"
                        ))
                        .clicked()
                    {
                        state.show_playlist_overlay = !state.show_playlist_overlay;
                    }
                    if state.show_playlist_overlay {
                        ui.checkbox(&mut state.show_playlist_journey, "Journey Lines")
                            .on_hover_text("Draw directional lines 1 -> 2 -> 3 in playlist order");
                        ui.checkbox(&mut state.playlist_only_filter, "Set Only")
                            .on_hover_text("Dim tracks outside the active playlist");
                    }
                }
                if ui.button("Reset View").clicked() {
                    state.zoom = 1.0;
                    state.pan = Vec2::ZERO;
                }
            });

            ui.add_space(4.0);

            // DJ Filter Strip
            toolbar_wrapped(ui, |ui| {
                prominent_search_bar(
                    ui,
                    "sonic_map_search",
                    &mut state.search,
                    "Highlight artist, title, genre, key (F3)",
                    &mut state.focus_search_requested,
                    220.0,
                    320.0,
                );

                let genre_text = state
                    .genre_filter
                    .as_deref()
                    .map(|g| format!("Genre: {g}"))
                    .unwrap_or_else(|| "Genre: All".to_string());
                egui::ComboBox::from_id_salt("sonic_genre_filter")
                    .width(150.0)
                    .selected_text(genre_text)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(state.genre_filter.is_none(), "All Genres")
                            .clicked()
                        {
                            state.genre_filter = None;
                        }
                        for gc in library_genres {
                            let active = state.genre_filter.as_deref() == Some(gc.genre.as_str());
                            if ui.selectable_label(active, &gc.genre).clicked() {
                                state.genre_filter = Some(gc.genre.clone());
                            }
                        }
                    });

                let bpm_txt = match state.bpm_window {
                    None => "BPM Lock: Off".to_string(),
                    Some(w) => format!("BPM: +/-{w:.0}"),
                };
                egui::ComboBox::from_id_salt("sonic_bpm_window")
                    .width(115.0)
                    .selected_text(bpm_txt)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut state.bpm_window, None, "Off");
                        ui.selectable_value(&mut state.bpm_window, Some(4.0), "+/- 4 BPM");
                        ui.selectable_value(&mut state.bpm_window, Some(6.0), "+/- 6 BPM");
                        ui.selectable_value(&mut state.bpm_window, Some(8.0), "+/- 8 BPM");
                    });

                ui.checkbox(&mut state.key_match_only, "Harmonic Key Match Only")
                    .on_hover_text("Dim tracks outside compatible Camelot keys of your selected/playing track");
            });
        });

    ui.add_space(6.0);

    // 2. Empty state before first build
    if points.is_empty() {
        egui::Frame::none()
            .fill(bg_surface())
            .stroke(Stroke::new(1.0_f32, border_subtle()))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::same(24.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(0.0));
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("Explore Your Library by How Tracks Actually Sound")
                            .size(18.0)
                            .strong()
                            .color(text_primary()),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "Builds an interactive 2D map from each track's Sub-Bass, Kick Punch, Air/Shimmer, Energy, Organic vs Electronic character, Harmonic Brightness, and optional Discogs-EffNet subcultures - 100% offline in pure Rust.",
                        )
                        .size(13.0)
                        .color(text_muted()),
                    );
                    ui.add_space(14.0);
                    if coverage.1 == 0 {
                        ui.label(
                            RichText::new("Scan or import tracks in Dashboard / Settings first.")
                                .size(13.0)
                                .color(accent_amber()),
                        );
                    } else if ui
                        .add_enabled(
                            !is_building,
                            egui::Button::new(
                                RichText::new(if is_building {
                                    "Building Sonic Map..."
                                } else {
                                    "Build Sonic Map Now"
                                })
                                .size(14.0)
                                .strong()
                                .color(text_on_primary_accent()),
                            )
                            .fill(accent_cyan())
                            .min_size(Vec2::new(210.0, 36.0)),
                        )
                        .clicked()
                    {
                        engine.send(EngineCommand::RunSonicMapAnalysis {
                            force_reanalyze: false,
                            use_neural_fusion: state.use_neural_fusion && regene_model_installed,
                        });
                    }
                    ui.add_space(16.0);
                });
            });
        return outcome;
    }

    // Resolve lookup index + reference track for BPM / Key matching
    let mut id_to_idx: HashMap<i64, usize> = HashMap::with_capacity(points.len());
    for (idx, pt) in points.iter().enumerate() {
        id_to_idx.insert(pt.track_id, idx);
    }

    if let Some(aid) = state.pending_autoplay_focus_id.take() {
        if id_to_idx.contains_key(&aid) {
            state.focused_track_id = Some(aid);
        }
    }

    let focused_idx = state.focused_track_id.and_then(|id| id_to_idx.get(&id).copied());
    let prev_playing_id = audio.current_track_id();
    let ref_idx = focused_idx.or_else(|| {
        audio
            .current_track_id()
            .and_then(|id| id_to_idx.get(&id).copied())
    });
    let ref_bpm = ref_idx.and_then(|i| points[i].bpm);
    let ref_key = ref_idx.and_then(|i| {
        points[i]
            .musical_key
            .as_deref()
            .and_then(parse_camelot_key)
    });

    // Update cached top-10 neighbors whenever focus changes
    let focused_id_resolved = focused_idx.map(|i| points[i].track_id);
    if state.cached_neighbors_for != focused_id_resolved {
        state.cached_neighbors = focused_idx
            .map(|idx| find_sonic_neighbors(points, idx, 10))
            .unwrap_or_default();
        state.cached_neighbors_for = focused_id_resolved;
    }

    let modal_open = state.context_menu.is_some()
        || state.confirm_permanent_ids.is_some()
        || state.tag_editor.is_some();

    // DJ Keyboard Shortcuts (active when no modal, context menu, or search box holds focus)
    if !ui.ctx().wants_keyboard_input() && !modal_open {
        if ui.input(|i| {
            !i.modifiers.ctrl && !i.modifiers.command && !i.modifiers.alt && i.key_pressed(egui::Key::P)
        }) {
            let targets: Vec<i64> = if let Some(playing_id) = audio.current_track_id() {
                vec![playing_id]
            } else if let Some(fid) = state.focused_track_id {
                vec![fid]
            } else if !state.lasso_selected_ids.is_empty() {
                state.lasso_selected_ids.clone()
            } else {
                Vec::new()
            };
            if targets.is_empty() {
                state.show_toast("Play, hover-audition, or select a track first (P)");
            } else {
                outcome.add_to_current_playlist_ids = targets;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Space)) {
            if audio.current_track_id().is_some() {
                audio.toggle_pause();
            } else if let Some(f_idx) = focused_idx {
                let pt = &points[f_idx];
                audio.play_track(
                    pt.track_id,
                    Path::new(&pt.file_path),
                    pt.duration_secs,
                    config.sonic_map_needle_drop,
                );
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::M)) {
            audio.toggle_mute();
        }
        if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            audio.seek_relative(-10.0);
        }
        if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
            audio.seek_relative(10.0);
        }
        if let Some(frac) = shift_digit_seek_fraction(ui) {
            audio.seek_fraction(frac);
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if state.lasso_active {
                state.lasso_active = false;
                state.lasso_screen_pts.clear();
            } else if !state.lasso_selected_ids.is_empty() {
                state.lasso_selected_ids.clear();
            } else {
                state.focused_track_id = None;
            }
        }
    }

    let show_inspector = focused_idx.is_some() || !state.lasso_selected_ids.is_empty();
    let inspector_w = if show_inspector && ui.available_width() >= 760.0 {
        295.0
    } else {
        0.0
    };
    let avail = ui.available_size();
    let canvas_w = if inspector_w > 0.0 {
        (avail.x - inspector_w - 8.0).max(260.0)
    } else {
        avail.x
    };
    let canvas_h = (avail.y - 4.0).max(320.0);

    // 3. Main Split: Canvas Left + Inspector Right
    ui.horizontal_top(|ui| {
        // --- Canvas Column ---
        ui.allocate_ui_with_layout(
            Vec2::new(canvas_w, canvas_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let canvas_bg = if is_light { bg_surface() } else { p.bg_extreme };
                egui::Frame::none()
                    .fill(canvas_bg)
                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                    .rounding(Rounding::same(8.0))
                    .show(ui, |ui| {
                        let plot_h = (canvas_h - 36.0).max(240.0);
                        let (rect, response) = ui.allocate_exact_size(
                            Vec2::new((canvas_w - 4.0).max(200.0), plot_h),
                            Sense::click_and_drag(),
                        );

                    // Scroll-wheel zoom toward cursor
                    let shift_held = ui.input(|i| i.modifiers.shift);
                    if !modal_open && response.hovered() {
                        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                        if scroll_y.abs() > 0.2 {
                            let old_zoom = state.zoom;
                            let factor = (1.0 + scroll_y * 0.0022).clamp(0.75, 1.35);
                            let new_zoom = (old_zoom * factor).clamp(0.5, 24.0);
                            if let Some(pointer) = ui.ctx().pointer_hover_pos() {
                                let offset = pointer - rect.center() - state.pan;
                                let ratio = new_zoom / old_zoom;
                                state.pan -= offset * (ratio - 1.0);
                            }
                            state.zoom = new_zoom;
                        }
                    }

                    if !modal_open && response.double_clicked() {
                        state.zoom = 1.0;
                        state.pan = Vec2::ZERO;
                    }

                    // Shift + Drag = Freehand Lasso, Drag on Dot = Drag to Set Builder, Plain Drag = Pan
                    if !modal_open && response.drag_started() {
                        if shift_held {
                            state.lasso_active = true;
                            state.dot_drag_active = false;
                            state.lasso_screen_pts.clear();
                            if let Some(pos) = response.interact_pointer_pos() {
                                state.lasso_screen_pts.push(pos);
                            }
                        } else {
                            state.lasso_active = false;
                            state.dot_drag_active = false;
                            let grab_pos = ui
                                .input(|i| i.pointer.press_origin())
                                .or_else(|| response.interact_pointer_pos())
                                .filter(|pos| rect.contains(*pos));
                            if let Some(mpos) = grab_pos {
                                let hit_r = (7.5 + state.zoom.sqrt() * 2.0).clamp(8.0, 16.0);
                                let hit_r2 = hit_r * hit_r;
                                let mut best: Option<(usize, f32)> = None;
                                for (idx, pt) in points.iter().enumerate() {
                                    let (wx, wy) = match state.lens {
                                        MapLens::SonicGalaxy => (pt.galaxy_x, pt.galaxy_y),
                                        MapLens::SoundAxes => (
                                            axis_value(pt, state.x_axis),
                                            axis_value(pt, state.y_axis),
                                        ),
                                    };
                                    let sp = world_to_screen(wx, wy, rect, state.zoom, state.pan);
                                    let d2 = sp.distance_sq(mpos);
                                    if d2 <= hit_r2 && best.is_none_or(|(_, bd)| d2 < bd) {
                                        best = Some((idx, d2));
                                    }
                                }
                                if let Some((idx, _)) = best {
                                    let pt = &points[idx];
                                    state.dot_drag_active = true;
                                    state.focused_track_id = Some(pt.track_id);
                                    let drag_ids = if state.lasso_selected_ids.len() > 1
                                        && state.lasso_selected_ids.contains(&pt.track_id)
                                    {
                                        state.lasso_selected_ids.clone()
                                    } else {
                                        vec![pt.track_id]
                                    };
                                    start_track_drag(ui.ctx(), drag_ids, &display_title(pt));
                                }
                            }
                        }
                    }
                    if !modal_open && response.dragged() {
                        if state.lasso_active {
                            if let Some(pos) = response.interact_pointer_pos() {
                                let push = state
                                    .lasso_screen_pts
                                    .last()
                                    .is_none_or(|prev| prev.distance(pos) >= 6.0);
                                if push {
                                    state.lasso_screen_pts.push(pos);
                                }
                            }
                        } else if !state.dot_drag_active {
                            state.pan += response.drag_delta();
                        }
                    }
                    if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                        state.dot_drag_active = false;
                    }

                    // Compute screen positions, filter state & spatial hash for visible dots
                    let query_lower = state.search.trim().to_ascii_lowercase();
                    let has_search = !query_lower.is_empty();
                    let mut screen_pts = Vec::with_capacity(points.len());
                    let mut matches_filter = vec![true; points.len()];
                    let mut matches_search = vec![false; points.len()];
                    let cell_px = 24.0_f32;
                    let mut spatial_hash: HashMap<(i32, i32), Vec<usize>> =
                        HashMap::with_capacity(points.len() / 2 + 1);

                    for (idx, pt) in points.iter().enumerate() {
                        let (wx, wy) = match state.lens {
                            MapLens::SonicGalaxy => (pt.galaxy_x, pt.galaxy_y),
                            MapLens::SoundAxes => {
                                (axis_value(pt, state.x_axis), axis_value(pt, state.y_axis))
                            }
                        };
                        let sp = world_to_screen(wx, wy, rect, state.zoom, state.pan);
                        screen_pts.push(sp);

                        let mut vis = true;
                        if let Some(ref gf) = state.genre_filter {
                            if !pt.genre.eq_ignore_ascii_case(gf) {
                                vis = false;
                            }
                        }
                        if vis {
                            if let (Some(win), Some(rb)) = (state.bpm_window, ref_bpm) {
                                let ok = pt
                                    .bpm
                                    .is_some_and(|b| (b - rb).abs() <= win as f64);
                                if !ok {
                                    vis = false;
                                }
                            }
                        }
                        if vis && state.key_match_only {
                            if let Some(rk) = ref_key {
                                let ck = pt
                                    .musical_key
                                    .as_deref()
                                    .and_then(parse_camelot_key);
                                let compat = ck.is_some_and(|k| {
                                    !matches!(
                                        camelot_compatibility(rk, k),
                                        KeyMatchLevel::Clash
                                    )
                                });
                                if !compat {
                                    vis = false;
                                }
                            }
                        }
                        matches_filter[idx] = vis;

                        if has_search {
                            let hit = pt.file_name.to_ascii_lowercase().contains(&query_lower)
                                || pt.genre.to_ascii_lowercase().contains(&query_lower)
                                || pt
                                    .artist
                                    .as_deref()
                                    .is_some_and(|a| a.to_ascii_lowercase().contains(&query_lower))
                                || pt
                                    .title
                                    .as_deref()
                                    .is_some_and(|t| t.to_ascii_lowercase().contains(&query_lower))
                                || pt
                                    .musical_key
                                    .as_deref()
                                    .is_some_and(|k| k.to_ascii_lowercase().contains(&query_lower));
                            matches_search[idx] = hit;
                        }

                        if rect.expand(24.0).contains(sp) {
                            let gx = (sp.x / cell_px).floor() as i32;
                            let gy = (sp.y / cell_px).floor() as i32;
                            spatial_hash.entry((gx, gy)).or_default().push(idx);
                        }
                    }

                    // Finish lasso polygon selection
                    if response.drag_stopped() && state.lasso_active {
                        state.lasso_active = false;
                        if state.lasso_screen_pts.len() >= 3 {
                            let mut picked = Vec::new();
                            for (idx, sp) in screen_pts.iter().enumerate() {
                                if matches_filter[idx]
                                    && (!has_search || matches_search[idx])
                                    && point_in_polygon(*sp, &state.lasso_screen_pts)
                                {
                                    picked.push(points[idx].track_id);
                                }
                            }
                            state.lasso_selected_ids = picked;
                        }
                        state.lasso_screen_pts.clear();
                    }

                    // O(1) spatial-hash hover lookup
                    let pointer_pos = ui.ctx().pointer_hover_pos().filter(|pos| rect.contains(*pos));
                    let hovered_idx = if state.lasso_active || state.dot_drag_active || modal_open {
                        None
                    } else if let Some(mpos) = pointer_pos {
                        let gx = (mpos.x / cell_px).floor() as i32;
                        let gy = (mpos.y / cell_px).floor() as i32;
                        let hit_r = (7.5 + state.zoom.sqrt() * 2.0).clamp(8.0, 16.0);
                        let hit_r2 = hit_r * hit_r;
                        let mut best: Option<(usize, f32)> = None;
                        for dx in -1..=1 {
                            for dy in -1..=1 {
                                if let Some(bucket) = spatial_hash.get(&(gx + dx, gy + dy)) {
                                    for &idx in bucket {
                                        let d2 = screen_pts[idx].distance_sq(mpos);
                                        if d2 <= hit_r2 {
                                            let prio_d2 = if matches_filter[idx] {
                                                d2
                                            } else {
                                                d2 + 40.0
                                            };
                                            if best.is_none_or(|(_, bd)| prio_d2 < bd) {
                                                best = Some((idx, prio_d2));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        best.map(|(i, _)| i)
                    } else {
                        None
                    };

                    // Click dot -> Focus + play; Click empty -> clear focus
                    if !modal_open && response.clicked() && !state.lasso_active {
                        if let Some(h_idx) = hovered_idx {
                            let pt = &points[h_idx];
                            state.focused_track_id = Some(pt.track_id);
                            audio.play_track(
                                pt.track_id,
                                Path::new(&pt.file_path),
                                pt.duration_secs,
                                config.sonic_map_needle_drop,
                            );
                        } else {
                            state.focused_track_id = None;
                        }
                    }

                    // Right-click dot -> Open floating DJ context menu
                    if !modal_open && response.secondary_clicked() && !state.lasso_active {
                        if let Some(h_idx) = hovered_idx {
                            let pt = &points[h_idx];
                            state.focused_track_id = Some(pt.track_id);
                            let menu_pos = response
                                .interact_pointer_pos()
                                .or(pointer_pos)
                                .unwrap_or(screen_pts[h_idx]);
                            open_context_menu_for_point(state, pt, menu_pos, true);
                        }
                    }

                    // Hover Audition (160ms dwell timer)
                    if !modal_open && state.hover_audition && !state.lasso_active && !response.dragged() {
                        if let Some(h_idx) = hovered_idx {
                            let hid = points[h_idx].track_id;
                            let now = Instant::now();
                            match state.hover_candidate {
                                Some((prev_id, started)) if prev_id == hid => {
                                    if now.duration_since(started).as_millis() >= 160 {
                                        if audio.current_track_id() != Some(hid) {
                                            let pt = &points[h_idx];
                                            audio.play_track(
                                                pt.track_id,
                                                Path::new(&pt.file_path),
                                                pt.duration_secs,
                                                config.sonic_map_needle_drop,
                                            );
                                        }
                                    } else {
                                        ui.ctx().request_repaint();
                                    }
                                }
                                _ => {
                                    state.hover_candidate = Some((hid, now));
                                    ui.ctx().request_repaint();
                                }
                            }
                        } else {
                            state.hover_candidate = None;
                        }
                    } else {
                        state.hover_candidate = None;
                    }

                    // Begin painting clipped to canvas rect
                    let painter = ui.painter_at(rect);
                    let grid_col = border_subtle().gamma_multiply(0.35);

                    match state.lens {
                        MapLens::SonicGalaxy => {
                            let center = world_to_screen(0.0, 0.0, rect, state.zoom, state.pan);
                            let base_r = rect.width().min(rect.height()) * 0.22 * state.zoom;
                            for mult in [0.9_f32, 1.85_f32] {
                                painter.circle_stroke(
                                    center,
                                    base_r * mult,
                                    Stroke::new(1.0_f32, grid_col),
                                );
                            }
                            painter.line_segment(
                                [
                                    Pos2::new(rect.left() + 8.0, center.y),
                                    Pos2::new(rect.right() - 8.0, center.y),
                                ],
                                Stroke::new(1.0_f32, grid_col),
                            );
                            painter.line_segment(
                                [
                                    Pos2::new(center.x, rect.top() + 8.0),
                                    Pos2::new(center.x, rect.bottom() - 8.0),
                                ],
                                Stroke::new(1.0_f32, grid_col),
                            );
                            let hint_col = text_muted().gamma_multiply(0.55);
                            painter.text(
                                Pos2::new(rect.left() + 10.0, rect.center().y - 10.0),
                                Align2::LEFT_BOTTOM,
                                "Organic / Airy",
                                FontId::proportional(10.5),
                                hint_col,
                            );
                            painter.text(
                                Pos2::new(rect.right() - 10.0, rect.center().y - 10.0),
                                Align2::RIGHT_BOTTOM,
                                "Electronic / Dense",
                                FontId::proportional(10.5),
                                hint_col,
                            );
                            painter.text(
                                Pos2::new(rect.center().x, rect.top() + 10.0),
                                Align2::CENTER_TOP,
                                "Loud / Bassy / Punchy",
                                FontId::proportional(10.5),
                                hint_col,
                            );
                            painter.text(
                                Pos2::new(rect.center().x, rect.bottom() - 10.0),
                                Align2::CENTER_BOTTOM,
                                "Gentle / Downtempo",
                                FontId::proportional(10.5),
                                hint_col,
                            );
                        }
                        MapLens::SoundAxes => {
                            let origin = world_to_screen(0.0, 0.0, rect, state.zoom, state.pan);
                            painter.line_segment(
                                [
                                    Pos2::new(rect.left() + 8.0, origin.y),
                                    Pos2::new(rect.right() - 8.0, origin.y),
                                ],
                                Stroke::new(1.0_f32, border_subtle().gamma_multiply(0.6)),
                            );
                            painter.line_segment(
                                [
                                    Pos2::new(origin.x, rect.top() + 8.0),
                                    Pos2::new(origin.x, rect.bottom() - 8.0),
                                ],
                                Stroke::new(1.0_f32, border_subtle().gamma_multiply(0.6)),
                            );
                            let (x_lo, x_hi) = state.x_axis.endpoints();
                            let (y_lo, y_hi) = state.y_axis.endpoints();
                            let lbl_col = text_muted().gamma_multiply(0.82);
                            painter.text(
                                Pos2::new(rect.left() + 10.0, rect.center().y - 6.0),
                                Align2::LEFT_BOTTOM,
                                x_lo,
                                FontId::proportional(11.0),
                                lbl_col,
                            );
                            painter.text(
                                Pos2::new(rect.right() - 10.0, rect.center().y - 6.0),
                                Align2::RIGHT_BOTTOM,
                                x_hi,
                                FontId::proportional(11.0),
                                lbl_col,
                            );
                            painter.text(
                                Pos2::new(rect.center().x, rect.top() + 10.0),
                                Align2::CENTER_TOP,
                                y_hi,
                                FontId::proportional(11.0),
                                lbl_col,
                            );
                            painter.text(
                                Pos2::new(rect.center().x, rect.bottom() - 10.0),
                                Align2::CENTER_BOTTOM,
                                y_lo,
                                FontId::proportional(11.0),
                                lbl_col,
                            );
                        }
                    }

                    // Constellation lines from focused track to its Top 10 Sonic Neighbors
                    if let Some(f_idx) = focused_idx {
                        let fp = screen_pts[f_idx];
                        let line_base = accent_cyan();
                        for &(n_idx, sim) in &state.cached_neighbors {
                            if let Some(&np) = screen_pts.get(n_idx) {
                                let alpha = ((sim * 0.65).clamp(0.18, 0.72) * 255.0) as u8;
                                let col = Color32::from_rgba_unmultiplied(
                                    line_base.r(),
                                    line_base.g(),
                                    line_base.b(),
                                    alpha,
                                );
                                painter.line_segment([fp, np], Stroke::new(1.25_f32, col));
                            }
                        }
                    }

                    // Active Playlist Journey Lines & Lookup
                    let playlist_pos_map: HashMap<i64, usize> =
                        if state.show_playlist_overlay && !active_playlist_track_ids.is_empty() {
                            active_playlist_track_ids
                                .iter()
                                .enumerate()
                                .map(|(i, &tid)| (tid, i + 1))
                                .collect()
                        } else {
                            HashMap::new()
                        };

                    if state.show_playlist_overlay
                        && state.show_playlist_journey
                        && active_playlist_track_ids.len() >= 2
                    {
                        let path_col = active_playlist_color.gamma_multiply(0.75);
                        let mut prev_pos: Option<Pos2> = None;
                        for &tid in active_playlist_track_ids {
                            if let Some(&p_idx) = id_to_idx.get(&tid) {
                                let curr_pos = screen_pts[p_idx];
                                if let Some(p_prev) = prev_pos {
                                    if rect.expand(40.0).contains(p_prev)
                                        || rect.expand(40.0).contains(curr_pos)
                                    {
                                        painter.line_segment(
                                            [p_prev, curr_pos],
                                            Stroke::new(1.8_f32, path_col),
                                        );
                                        let dir = curr_pos - p_prev;
                                        let len = dir.length();
                                        if len > 24.0 {
                                            let u = dir / len;
                                            let perp = Vec2::new(-u.y, u.x);
                                            let mid = p_prev + u * (len * 0.55);
                                            let tip = mid + u * 4.5;
                                            let w1 = mid - u * 2.5 + perp * 3.0;
                                            let w2 = mid - u * 2.5 - perp * 3.0;
                                            painter.add(egui::Shape::convex_polygon(
                                                vec![tip, w1, w2],
                                                path_col,
                                                Stroke::NONE,
                                            ));
                                        }
                                    }
                                }
                                prev_pos = Some(curr_pos);
                            }
                        }
                    }

                    let playing_id = audio.current_track_id();
                    let lasso_set: HashSet<i64> =
                        state.lasso_selected_ids.iter().copied().collect();
                    let neighbor_set: HashSet<usize> =
                        state.cached_neighbors.iter().map(|&(i, _)| i).collect();

                    let density_scale = (450.0 / (points.len() as f32 + 150.0)).clamp(0.65, 1.3);
                    let base_dot_r = (3.4 * density_scale * state.zoom.powf(0.28)).clamp(2.4, 8.0);

                    let pulse_t = ui.input(|i| i.time);
                    let pulse = ((pulse_t * 4.2).sin() * 0.5 + 0.5) as f32;
                    let mut any_search_hits = false;
                    let set_only_active =
                        state.show_playlist_overlay && state.playlist_only_filter && !playlist_pos_map.is_empty();

                    // Draw dots
                    for (idx, pt) in points.iter().enumerate() {
                        let sp = screen_pts[idx];
                        if !rect.expand(16.0).contains(sp) {
                            continue;
                        }

                        let mut col = match state.color_mode {
                            MapColorMode::SonicEnergy => {
                                sonic_energy_color(&pt.features, is_light)
                            }
                            MapColorMode::Genre => genre_color(&pt.genre),
                            MapColorMode::BpmHeatmap => bpm_heatmap_color(pt.bpm, is_light),
                            MapColorMode::KeyMatch => {
                                let ck = pt
                                    .musical_key
                                    .as_deref()
                                    .and_then(parse_camelot_key);
                                key_match_color(ref_key, ck, is_light)
                            }
                        };

                        let visible_pass = matches_filter[idx];
                        let search_hit = has_search && matches_search[idx];
                        if search_hit {
                            any_search_hits = true;
                        }
                        let is_focused = focused_idx == Some(idx);
                        let is_playing = playing_id == Some(pt.track_id);
                        let is_hovered = hovered_idx == Some(idx);
                        let is_lassoed = lasso_set.contains(&pt.track_id);
                        let is_neighbor = neighbor_set.contains(&idx);
                        let set_order = playlist_pos_map.get(&pt.track_id).copied();
                        let in_set = set_order.is_some();

                        let dimmed = !visible_pass
                            || (set_only_active && !in_set && !is_focused && !is_playing)
                            || (has_search
                                && !search_hit
                                && !in_set
                                && !is_focused
                                && !is_playing
                                && !is_lassoed);

                        let mut r = base_dot_r;
                        if dimmed {
                            col = col.gamma_multiply(0.22);
                            r *= 0.80;
                        } else if in_set {
                            r = (r * 1.32).max(4.4);
                        } else if is_neighbor {
                            r *= 1.25;
                        }

                        painter.circle_filled(sp, r, col);

                        if let Some(order_num) = set_order {
                            painter.circle_stroke(
                                sp,
                                r + 1.4,
                                Stroke::new(1.5_f32, bg_surface()),
                            );
                            painter.circle_stroke(
                                sp,
                                r + 3.2,
                                Stroke::new(2.2_f32, active_playlist_color),
                            );
                            if state.zoom >= 1.05 || playlist_pos_map.len() <= 25 || is_hovered {
                                painter.text(
                                    Pos2::new(sp.x + r + 4.5, sp.y - r - 2.0),
                                    Align2::LEFT_BOTTOM,
                                    format!("{order_num}"),
                                    FontId::proportional(10.0),
                                    active_playlist_color,
                                );
                            }
                        }

                        if is_lassoed {
                            painter.circle_stroke(
                                sp,
                                r + 3.0,
                                Stroke::new(1.8_f32, accent_amber()),
                            );
                        }
                        if search_hit && !dimmed {
                            painter.circle_stroke(
                                sp,
                                r + 2.5 + pulse * 3.0,
                                Stroke::new(1.5_f32, accent_cyan()),
                            );
                        }
                        if is_neighbor && !dimmed {
                            painter.circle_stroke(
                                sp,
                                r + 2.0,
                                Stroke::new(1.2_f32, accent_cyan().gamma_multiply(0.75)),
                            );
                        }
                        if is_focused {
                            painter.circle_stroke(
                                sp,
                                r + 4.0,
                                Stroke::new(2.2_f32, text_primary()),
                            );
                        }
                        if is_playing {
                            painter.circle_stroke(
                                sp,
                                r + 4.0 + pulse * 3.5,
                                Stroke::new(2.0_f32, accent_emerald()),
                            );
                        }
                        if is_hovered {
                            painter.circle_stroke(
                                sp,
                                r + 3.2,
                                Stroke::new(1.6_f32, text_primary()),
                            );
                        }
                    }

                    if (any_search_hits || playing_id.is_some()) && ui.ctx().is_pointer_over_area()
                    {
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(60));
                    } else if playing_id.is_some() || any_search_hits {
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(90));
                    }

                    // Genre territory labels (Every Noise at Once feel in Sonic Galaxy mode)
                    if state.lens == MapLens::SonicGalaxy
                        && state.show_genre_labels
                        && state.zoom <= 4.5
                    {
                        let mut by_genre: BTreeMap<&str, Vec<(f32, f32)>> = BTreeMap::new();
                        for (idx, pt) in points.iter().enumerate() {
                            if !matches_filter[idx] {
                                continue;
                            }
                            let g = pt.genre.trim();
                            if g.is_empty()
                                || g.eq_ignore_ascii_case("UNKNOWN")
                                || g.eq_ignore_ascii_case("DUPES")
                            {
                                continue;
                            }
                            by_genre
                                .entry(g)
                                .or_default()
                                .push((pt.galaxy_x, pt.galaxy_y));
                        }

                        let mut genre_clusters: Vec<(&str, usize, Pos2)> = by_genre
                            .into_iter()
                            .filter(|(_, pts)| pts.len() >= 2 || points.len() <= 25)
                            .map(|(g, mut pts)| {
                                pts.sort_by(|a, b| {
                                    a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)
                                });
                                let mx = pts[pts.len() / 2].0;
                                pts.sort_by(|a, b| {
                                    a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)
                                });
                                let my = pts[pts.len() / 2].1;
                                let sp = world_to_screen(mx, my, rect, state.zoom, state.pan);
                                (g, pts.len(), sp)
                            })
                            .filter(|(_, _, sp)| rect.shrink(28.0).contains(*sp))
                            .collect();

                        genre_clusters.sort_by_key(|a| std::cmp::Reverse(a.1));

                        let fade = (1.0 - ((state.zoom - 2.2).max(0.0) / 2.3)).clamp(0.18, 1.0);
                        let mut placed_rects: Vec<Rect> = Vec::new();
                        for (g, _, sp) in genre_clusters.into_iter().take(28) {
                            let text_col = genre_color(g).gamma_multiply(0.88 * fade);
                            let galley = painter.layout_no_wrap(
                                g.to_string(),
                                FontId::proportional(11.5),
                                text_col,
                            );
                            let sz = galley.size() + Vec2::new(8.0, 4.0);
                            let lbl_rect = Rect::from_center_size(sp, sz);
                            if placed_rects.iter().any(|r| r.intersects(lbl_rect)) {
                                continue;
                            }
                            let bg = if is_light {
                                Color32::from_rgba_unmultiplied(
                                    bg_surface().r(),
                                    bg_surface().g(),
                                    bg_surface().b(),
                                    (175.0 * fade) as u8,
                                )
                            } else {
                                Color32::from_rgba_unmultiplied(
                                    p.bg_extreme.r(),
                                    p.bg_extreme.g(),
                                    p.bg_extreme.b(),
                                    (175.0 * fade) as u8,
                                )
                            };
                            painter.rect_filled(lbl_rect, Rounding::same(4.0), bg);
                            painter.galley(
                                lbl_rect.min + Vec2::new(4.0, 2.0),
                                galley,
                                text_col,
                            );
                            placed_rects.push(lbl_rect);
                        }
                    }

                    // Active lasso stroke overlay
                    if state.lasso_active && state.lasso_screen_pts.len() >= 2 {
                        let lasso_col = accent_amber();
                        for pair in state.lasso_screen_pts.windows(2) {
                            painter.line_segment(
                                [pair[0], pair[1]],
                                Stroke::new(2.0_f32, lasso_col),
                            );
                        }
                        if state.lasso_screen_pts.len() >= 3 {
                            let first = state.lasso_screen_pts[0];
                            let last = *state.lasso_screen_pts.last().unwrap();
                            painter.line_segment(
                                [last, first],
                                Stroke::new(1.2_f32, lasso_col.gamma_multiply(0.65)),
                            );
                        }
                    }

                    // Floating Lasso Action Bar at top-center of canvas
                    if !state.lasso_selected_ids.is_empty() {
                        let bar_rect = Rect::from_center_size(
                            Pos2::new(rect.center().x, rect.top() + 24.0),
                            Vec2::new(310.0_f32.min(rect.width() - 24.0), 34.0),
                        );
                        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(bar_rect), |ui| {
                            egui::Frame::none()
                                .fill(tint_surface(accent_amber(), 0.22))
                                .stroke(Stroke::new(1.2_f32, accent_amber()))
                                .rounding(Rounding::same(16.0))
                                .inner_margin(Margin::symmetric(12.0, 5.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} lassoed",
                                                state.lasso_selected_ids.len()
                                            ))
                                            .size(12.0)
                                            .strong()
                                            .color(text_primary()),
                                        );
                                        if ui
                                            .button(
                                                RichText::new("+ Add to Set Builder")
                                                    .size(11.5)
                                                    .strong()
                                                    .color(text_on_accent()),
                                            )
                                            .clicked()
                                        {
                                            outcome.add_to_current_playlist_ids =
                                                state.lasso_selected_ids.clone();
                                            outcome.open_playlist_panel = true;
                                        }
                                        if ui.button("Clear").clicked() {
                                            state.lasso_selected_ids.clear();
                                        }
                                    });
                                });
                        });
                    }

                    // Floating Hover Tooltip Card
                    if let (Some(h_idx), Some(mpos)) = (hovered_idx, pointer_pos) {
                        let pt = &points[h_idx];
                        let title = display_title(pt);
                        let bpm_str = pt
                            .bpm
                            .map(|b| format!("{b:.0} BPM"))
                            .unwrap_or_else(|| "-- BPM".to_string());
                        let key_str = pt
                            .musical_key
                            .as_deref()
                            .unwrap_or("--");
                        let dna_line = format!(
                            "Sub {:.0}%  Kick {:.0}%  Air {:.0}%  Energy {:.0}%",
                            pt.features.sub_bass * 100.0,
                            pt.features.kick_punch * 100.0,
                            pt.features.air_shimmer * 100.0,
                            pt.features.energy * 100.0,
                        );

                        let tip_w = 275.0_f32;
                        let tip_h = 68.0_f32;
                        let tx = if mpos.x + 16.0 + tip_w > rect.right() {
                            (mpos.x - tip_w - 12.0).max(rect.left() + 6.0)
                        } else {
                            mpos.x + 16.0
                        };
                        let ty = if mpos.y + 12.0 + tip_h > rect.bottom() {
                            (mpos.y - tip_h - 10.0).max(rect.top() + 6.0)
                        } else {
                            mpos.y + 12.0
                        };
                        let tip_rect = Rect::from_min_size(Pos2::new(tx, ty), Vec2::new(tip_w, tip_h));
                        painter.rect(
                            tip_rect,
                            Rounding::same(6.0),
                            bg_elevated(),
                            Stroke::new(1.0_f32, border_subtle()),
                        );
                        painter.text(
                            Pos2::new(tip_rect.left() + 9.0, tip_rect.top() + 8.0),
                            Align2::LEFT_TOP,
                            truncate_label(&title, 34),
                            FontId::proportional(12.5),
                            text_primary(),
                        );
                        painter.text(
                            Pos2::new(tip_rect.left() + 9.0, tip_rect.top() + 26.0),
                            Align2::LEFT_TOP,
                            format!("{}  |  {}  |  {}", pt.genre, bpm_str, key_str),
                            FontId::proportional(11.0),
                            accent_cyan(),
                        );
                        painter.text(
                            Pos2::new(tip_rect.left() + 9.0, tip_rect.top() + 44.0),
                            Align2::LEFT_TOP,
                            dna_line,
                            FontId::proportional(10.5),
                            text_muted(),
                        );
                    }

                    // Floating Toast Banner (P hotkey / playlist / action feedback)
                    if let Some((toast_msg, created_at)) = state.toast.clone() {
                        if created_at.elapsed().as_secs_f32() < 2.6 {
                            let toast_w = (toast_msg.len() as f32 * 7.2 + 32.0)
                                .clamp(190.0, rect.width() - 28.0);
                            let toast_rect = Rect::from_center_size(
                                Pos2::new(rect.center().x, rect.bottom() - 26.0),
                                Vec2::new(toast_w, 30.0),
                            );
                            painter.rect(
                                toast_rect,
                                Rounding::same(14.0),
                                tint_surface(accent_emerald(), 0.24),
                                Stroke::new(1.2_f32, accent_emerald()),
                            );
                            painter.text(
                                toast_rect.center(),
                                Align2::CENTER_CENTER,
                                &toast_msg,
                                FontId::proportional(12.0),
                                text_primary(),
                            );
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(120));
                        } else {
                            state.toast = None;
                        }
                    }

                    // Bottom Legend & Shortcut Hint Bar
                    egui::Frame::none()
                        .inner_margin(Margin::symmetric(8.0, 4.0))
                        .show(ui, |ui| {
                            let legend_txt = match state.color_mode {
                                MapColorMode::SonicEnergy => {
                                    "Violet/Indigo: Gentle/Organic   Cyan: Airy/Melodic   Amber: Groovy   Red/Orange: Loud/Bassy/Punchy"
                                }
                                MapColorMode::Genre => "Dot color = Track Genre folder palette",
                                MapColorMode::BpmHeatmap => {
                                    "Indigo: <=90 BPM   Cyan: 105 BPM   Green: 125 BPM   Amber: 140 BPM   Red: 165+ BPM"
                                }
                                MapColorMode::KeyMatch => {
                                    "Emerald: Exact Key   Cyan: Adjacent (+/-1 / rel)   Amber: Energy Boost   Gray: Clash"
                                }
                            };
                            responsive_split_bar(
                                ui,
                                "sonic_map_footer_bar",
                                920.0,
                                |ui| {
                                    ui.label(RichText::new(legend_txt).size(11.0).color(text_muted()));
                                },
                                |ui| {
                                    ui.label(
                                        RichText::new(
                                            "Scroll: Zoom  |  Drag: Pan  |  Shift+Drag: Lasso  |  P: Add Playing  |  Right-Click: Actions",
                                        )
                                        .size(11.0)
                                        .color(text_muted()),
                                    );
                                },
                            );
                        });
                });
            },
        );

        // --- Right Sonic Inspector Column ---
        if inspector_w > 0.0 {
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(
                Vec2::new(inspector_w, canvas_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                egui::Frame::none()
                    .fill(bg_surface())
                    .stroke(Stroke::new(1.0_f32, border_subtle()))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::same(10.0))
                    .show(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt("sonic_inspector_scroll")
                            .show(ui, |ui| {
                                if !state.lasso_selected_ids.is_empty() && focused_idx.is_none() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Lasso Selection ({} tracks)",
                                            state.lasso_selected_ids.len()
                                        ))
                                        .size(14.0)
                                        .strong()
                                        .color(text_primary()),
                                    );
                                    ui.add_space(6.0);
                                    if ui
                                        .button(
                                            RichText::new("+ Add All Lassoed to Set Builder")
                                                .strong()
                                                .color(text_on_accent()),
                                        )
                                        .clicked()
                                    {
                                        outcome.add_to_current_playlist_ids =
                                            state.lasso_selected_ids.clone();
                                        outcome.open_playlist_panel = true;
                                    }
                                    ui.add_space(6.0);
                                    let mut pending_lasso_menu: Option<(usize, Pos2)> = None;
                                    let row_font = list_text_size();
                                    for &tid in state.lasso_selected_ids.iter().take(40) {
                                        if let Some(&p_idx) = id_to_idx.get(&tid) {
                                            let pt = &points[p_idx];
                                            ui.horizontal(|ui| {
                                                let lbl_resp = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(truncate_label(
                                                                &display_title(pt),
                                                                26,
                                                            ))
                                                            .size(row_font)
                                                            .color(text_primary()),
                                                        )
                                                        .sense(egui::Sense::click_and_drag()),
                                                    )
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .on_hover_text(
                                                        "Click to play • Drag to Set Builder • Right-click for menu",
                                                    );
                                                if lbl_resp.drag_started() {
                                                    start_track_drag(
                                                        ui.ctx(),
                                                        vec![pt.track_id],
                                                        &display_title(pt),
                                                    );
                                                }
                                                if lbl_resp.clicked() {
                                                    state.focused_track_id = Some(pt.track_id);
                                                    audio.play_track(
                                                        pt.track_id,
                                                        Path::new(&pt.file_path),
                                                        pt.duration_secs,
                                                        config.sonic_map_needle_drop,
                                                    );
                                                }
                                                if lbl_resp.secondary_clicked() {
                                                    let pos = lbl_resp
                                                        .interact_pointer_pos()
                                                        .unwrap_or(lbl_resp.rect.left_bottom());
                                                    pending_lasso_menu = Some((p_idx, pos));
                                                }
                                            });
                                        }
                                    }
                                    if let Some((p_idx, pos)) = pending_lasso_menu {
                                        open_context_menu_for_point(
                                            state,
                                            &points[p_idx],
                                            pos,
                                            true,
                                        );
                                    }
                                } else if let Some(f_idx) = focused_idx {
                                    let pt = &points[f_idx];
                                    ui.label(
                                        RichText::new(display_title(pt))
                                            .size(14.0)
                                            .strong()
                                            .color(text_primary()),
                                    );
                                    ui.add_space(3.0);
                                    ui.horizontal_wrapped(|ui| {
                                        status_pill(ui, &pt.genre, genre_color(&pt.genre));
                                        if let Some(b) = pt.bpm {
                                            status_pill(ui, &format!("{b:.0} BPM"), accent_cyan());
                                        }
                                        if let Some(ref k) = pt.musical_key {
                                            status_pill(ui, k, accent_purple());
                                        }
                                    });
                                    ui.add_space(6.0);

                                    let is_cur = audio.current_track_id() == Some(pt.track_id);
                                    let mut open_focus_menu_at: Option<Pos2> = None;
                                    let nd_pct = config.needle_drop_percent.clamp(5, 80);
                                    ui.horizontal_wrapped(|ui| {
                                        let play_lbl = if is_cur {
                                            "Stop".to_string()
                                        } else if config.sonic_map_needle_drop {
                                            format!("Play ({nd_pct}% Drop)")
                                        } else {
                                            "Play".to_string()
                                        };
                                        if ui.button(play_lbl).clicked() {
                                            if is_cur {
                                                audio.toggle_track(
                                                    pt.track_id,
                                                    Path::new(&pt.file_path),
                                                    pt.duration_secs,
                                                );
                                            } else {
                                                audio.play_track(
                                                    pt.track_id,
                                                    Path::new(&pt.file_path),
                                                    pt.duration_secs,
                                                    config.sonic_map_needle_drop,
                                                );
                                            }
                                        }
                                        if ui
                                            .button("+ Set")
                                            .on_hover_text("Add to current set without shifting layout")
                                            .clicked()
                                        {
                                            outcome.add_to_current_playlist_ids.push(pt.track_id);
                                        }
                                        if ui.button("Folder").clicked() {
                                            let p = Path::new(&pt.file_path);
                                            open_in_explorer(p.parent().unwrap_or(p));
                                        }
                                        let act_resp = ui.button("Actions...");
                                        if act_resp.clicked() {
                                            open_focus_menu_at = Some(act_resp.rect.left_bottom());
                                        }
                                    });
                                    if let Some(pos) = open_focus_menu_at {
                                        open_context_menu_for_point(state, pt, pos, false);
                                    }

                                    if is_cur {
                                        ui.add_space(4.0);
                                        render_inline_scrubber(
                                            ui,
                                            ("sonic_scrub", pt.track_id),
                                            (inspector_w - 86.0).max(110.0),
                                            audio,
                                        );
                                    }

                                    ui.add_space(6.0);
                                    ui.separator();
                                    ui.label(
                                        RichText::new("Elemental Sonic DNA")
                                            .size(13.0)
                                            .strong()
                                            .color(text_primary()),
                                    );
                                    ui.add_space(4.0);
                                    render_dna_bar(ui, "Sub-Bass (20-80)", pt.features.sub_bass, accent_red());
                                    render_dna_bar(ui, "Bass Body (80-250)", pt.features.bass_body, accent_orange());
                                    render_dna_bar(ui, "Kick Punch", pt.features.kick_punch, accent_amber());
                                    render_dna_bar(ui, "Energy / Loud", pt.features.energy, accent_emerald());
                                    render_dna_bar(ui, "Air / Shimmer", pt.features.air_shimmer, accent_cyan());
                                    render_dna_bar(ui, "Organic Feel", pt.features.organic_score, accent_purple());
                                    render_dna_bar(
                                        ui,
                                        "Major / Bright",
                                        pt.features.harmonic_brightness,
                                        accent_cyan(),
                                    );

                                    ui.add_space(6.0);
                                    ui.separator();
                                    ui.label(
                                        RichText::new("Closest Sonic Neighbors")
                                            .size(13.0)
                                            .strong()
                                            .color(text_primary()),
                                    );
                                    ui.add_space(4.0);

                                    let mut pending_nb_menu: Option<(usize, Pos2)> = None;
                                    let row_font = list_text_size();
                                    let sub_font = list_text_secondary_size();
                                    for &(n_idx, sim) in &state.cached_neighbors {
                                        let nb = &points[n_idx];
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("{:.0}%", sim * 100.0))
                                                    .size(sub_font)
                                                    .strong()
                                                    .color(accent_cyan()),
                                            );
                                            let row_resp = ui
                                                .add(
                                                    egui::Label::new(
                                                        RichText::new(truncate_label(
                                                            &display_title(nb),
                                                            22,
                                                        ))
                                                        .size(row_font)
                                                        .color(text_primary()),
                                                    )
                                                    .sense(egui::Sense::click_and_drag()),
                                                )
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(format!(
                                                    "{}\nGenre: {} | BPM: {} | Key: {}\n(Click to play • Drag to Set Builder • Right-click for actions)",
                                                    display_title(nb),
                                                    nb.genre,
                                                    nb.bpm
                                                        .map(|b| format!("{b:.0}"))
                                                        .unwrap_or_else(|| "-".into()),
                                                    nb.musical_key.as_deref().unwrap_or("-")
                                                ));
                                            if row_resp.drag_started() {
                                                start_track_drag(
                                                    ui.ctx(),
                                                    vec![nb.track_id],
                                                    &display_title(nb),
                                                );
                                            }
                                            if row_resp.clicked() {
                                                state.focused_track_id = Some(nb.track_id);
                                                let mut q = Vec::with_capacity(state.cached_neighbors.len() + 1);
                                                q.push(PlaybackQueueItem::new(
                                                    pt.track_id,
                                                    std::path::PathBuf::from(&pt.file_path),
                                                    pt.duration_secs,
                                                ));
                                                for &(ci, _) in &state.cached_neighbors {
                                                    let npt = &points[ci];
                                                    if !q.iter().any(|it| it.track_id == npt.track_id) {
                                                        q.push(PlaybackQueueItem::new(
                                                            npt.track_id,
                                                            std::path::PathBuf::from(&npt.file_path),
                                                            npt.duration_secs,
                                                        ));
                                                    }
                                                }
                                                audio.set_playback_queue(PlaybackSource::SonicMap, q);
                                                audio.play_track(
                                                    nb.track_id,
                                                    Path::new(&nb.file_path),
                                                    nb.duration_secs,
                                                    config.sonic_map_needle_drop,
                                                );
                                            }
                                            if row_resp.secondary_clicked() {
                                                let pos = row_resp
                                                    .interact_pointer_pos()
                                                    .unwrap_or(row_resp.rect.left_bottom());
                                                pending_nb_menu = Some((n_idx, pos));
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .small_button("+")
                                                        .on_hover_text("Add to current set")
                                                        .clicked()
                                                    {
                                                        outcome
                                                            .add_to_current_playlist_ids
                                                            .push(nb.track_id);
                                                    }
                                                },
                                            );
                                        });
                                    }
                                    if let Some((n_idx, pos)) = pending_nb_menu {
                                        state.focused_track_id = Some(points[n_idx].track_id);
                                        open_context_menu_for_point(
                                            state,
                                            &points[n_idx],
                                            pos,
                                            false,
                                        );
                                    }
                                }
                            });
                    });
                },
            );
        }
    });

    // Foreground context menu, permanent delete confirmation, and shared tag editor modal
    render_sonic_context_menu(
        ui.ctx(),
        config,
        library_genres,
        playlists,
        active_playlist_name,
        state,
        audio,
        engine,
        &mut outcome,
    );
    render_sonic_permanent_delete_modal(ui.ctx(), state, audio, engine);
    if render_shared_tag_editor_modal(
        ui.ctx(),
        config,
        library_genres,
        &mut state.tag_editor,
        audio,
        engine,
    ) {
        outcome.config_changed = true;
    }

    let now_playing = audio.current_track_id();
    if let Some(cid) = now_playing {
        let playing_in_map_ctx = id_to_idx.contains_key(&cid)
            && (now_playing != prev_playing_id
                || audio.queue_source() == Some(PlaybackSource::SonicMap));
        if playing_in_map_ctx {
            let mut q = Vec::with_capacity(state.cached_neighbors.len() + 1);
            if let Some(f_idx) = focused_idx {
                let fpt = &points[f_idx];
                q.push(PlaybackQueueItem::new(
                    fpt.track_id,
                    std::path::PathBuf::from(&fpt.file_path),
                    fpt.duration_secs,
                ));
            }
            for &(ci, _) in &state.cached_neighbors {
                let npt = &points[ci];
                if !q.iter().any(|it| it.track_id == npt.track_id) {
                    q.push(PlaybackQueueItem::new(
                        npt.track_id,
                        std::path::PathBuf::from(&npt.file_path),
                        npt.duration_secs,
                    ));
                }
            }
            if !q.iter().any(|it| it.track_id == cid) {
                if let Some(&p_idx) = id_to_idx.get(&cid) {
                    let cur_pt = &points[p_idx];
                    q.insert(
                        0,
                        PlaybackQueueItem::new(
                            cur_pt.track_id,
                            std::path::PathBuf::from(&cur_pt.file_path),
                            cur_pt.duration_secs,
                        ),
                    );
                }
            }
            if !q.is_empty() {
                audio.set_playback_queue(PlaybackSource::SonicMap, q);
            }
        }
    }

    outcome
}

fn open_context_menu_for_point(
    state: &mut SonicMapViewState,
    pt: &SonicMapPoint,
    pos: Pos2,
    use_lasso_if_member: bool,
) {
    let target_ids = if use_lasso_if_member && state.lasso_selected_ids.contains(&pt.track_id) {
        state.lasso_selected_ids.clone()
    } else {
        vec![pt.track_id]
    };
    state.context_menu = Some(SonicMapContextMenu {
        pos,
        target_ids,
        primary_track_id: pt.track_id,
        primary_label: display_title(pt),
        primary_path: pt.file_path.clone(),
        primary_duration: pt.duration_secs,
        genre_input: String::new(),
        genre_highlighted_idx: 0,
        playlist_picker_open: false,
        playlist_search: String::new(),
        playlist_search_just_opened: false,
        just_opened: true,
    });
}

fn apply_sonic_genre_reassignment(
    target_ids: &[i64],
    chosen_genre: &str,
    config: &mut AppConfig,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    state: &mut SonicMapViewState,
) {
    let trimmed = chosen_genre.trim();
    if trimmed.is_empty() || target_ids.is_empty() {
        return;
    }
    if let Some(playing_id) = audio.current_track_id() {
        if target_ids.contains(&playing_id) {
            audio.stop();
        }
    }
    engine.send(EngineCommand::ReassignTracksGenre {
        track_ids: target_ids.to_vec(),
        new_genre: trimmed.to_string(),
    });
    config.record_recent_genre(trimmed);
    let verb = if config.is_in_place_mode() {
        "Tagged"
    } else {
        "Moved"
    };
    state.show_toast(format!("{verb} {} track(s) -> {trimmed}", target_ids.len()));
}

#[allow(clippy::too_many_arguments)]
fn render_sonic_context_menu(
    ctx: &egui::Context,
    config: &mut AppConfig,
    library_genres: &[GenreCount],
    playlists: &[PlaylistSummary],
    active_playlist_name: &str,
    state: &mut SonicMapViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
    outcome: &mut SonicMapOutcome,
) {
    let Some(mut menu) = state.context_menu.take() else {
        return;
    };
    let in_place = config.is_in_place_mode();

    let all_genres = collect_all_genres(&config.genre_aliases, library_genres);
    let needle = menu.genre_input.trim().to_lowercase();
    let filtered = filter_genres_by_query(&all_genres, &config.recent_assigned_genres, &needle);

    if !filtered.is_empty() {
        menu.genre_highlighted_idx = menu.genre_highlighted_idx.min(filtered.len() - 1);
    } else {
        menu.genre_highlighted_idx = 0;
    }

    let mut close_menu = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close_menu = true;
    }

    let area_resp = egui::Area::new(egui::Id::new("sonic_map_track_context_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(menu.pos)
        .constrain(true)
        .show(ctx, |ui| {
            context_menu_frame().show(ui, |ui| {
                ui.set_width(285.0);
                let header_lbl = if menu.target_ids.len() == 1 {
                    truncate_label(&menu.primary_label, 34)
                } else {
                    format!("{} lassoed tracks", menu.target_ids.len())
                };
                ui.label(RichText::new(header_lbl).strong().size(12.5).color(text_primary()));
                ui.add_space(4.0);

                // --- Section 1: Playlists ---
                if ui
                    .selectable_label(
                        false,
                        format!("Add to Current Set ({active_playlist_name}) (P)"),
                    )
                    .clicked()
                {
                    outcome.add_to_current_playlist_ids = menu.target_ids.clone();
                    close_menu = true;
                }

                let picker_arrow = if menu.playlist_picker_open { "v" } else { ">" };
                if ui
                    .selectable_label(
                        menu.playlist_picker_open,
                        format!("{picker_arrow} Add to Any Playlist..."),
                    )
                    .clicked()
                {
                    menu.playlist_picker_open = !menu.playlist_picker_open;
                    if menu.playlist_picker_open {
                        menu.playlist_search_just_opened = true;
                    }
                }

                    if menu.playlist_picker_open {
                        egui::Frame::none()
                            .fill(bg_elevated())
                            .stroke(Stroke::new(1.0_f32, border_subtle()))
                            .rounding(Rounding::same(6.0))
                            .inner_margin(Margin::same(6.0))
                            .show(ui, |ui| {
                                ui.set_min_width(260.0);
                                let pl_search_resp = ui.add(
                                    egui::TextEdit::singleline(&mut menu.playlist_search)
                                        .hint_text("Search or create playlist...")
                                        .desired_width(248.0),
                                );
                                if menu.playlist_search_just_opened {
                                    pl_search_resp.request_focus();
                                    menu.playlist_search_just_opened = false;
                                }
                                let pq = menu.playlist_search.trim().to_ascii_lowercase();
                                let matched_pl: Vec<&PlaylistSummary> = playlists
                                    .iter()
                                    .filter(|pl| {
                                        pq.is_empty() || pl.name.to_ascii_lowercase().contains(&pq)
                                    })
                                    .collect();
                                let exact_match = !pq.is_empty()
                                    && playlists
                                        .iter()
                                        .any(|pl| pl.name.trim().eq_ignore_ascii_case(&pq));

                                ui.add_space(3.0);
                                if !matched_pl.is_empty() {
                                    ScrollArea::vertical()
                                        .id_salt("sonic_ctx_playlist_scroll")
                                        .max_height(130.0)
                                        .show(ui, |ui| {
                                            for pl in matched_pl {
                                                let lbl =
                                                    format!("{} ({})", pl.name, pl.track_count);
                                                if ui.selectable_label(false, lbl).clicked() {
                                                    outcome.add_to_existing_playlist = Some((
                                                        pl.id,
                                                        pl.name.clone(),
                                                        menu.target_ids.clone(),
                                                    ));
                                                    close_menu = true;
                                                }
                                            }
                                        });
                                } else {
                                    ui.label(
                                        RichText::new("No matching saved playlists")
                                            .size(11.0)
                                            .color(text_muted()),
                                    );
                                }

                                let raw_new_name = menu.playlist_search.trim();
                                if !raw_new_name.is_empty() && !exact_match {
                                    ui.add_space(3.0);
                                    if ui
                                        .button(
                                            RichText::new(format!(
                                                "+ Create \"{raw_new_name}\" & Add"
                                            ))
                                            .size(11.5)
                                            .strong()
                                            .color(accent_emerald()),
                                        )
                                        .clicked()
                                    {
                                        outcome.create_playlist_with_tracks = Some((
                                            raw_new_name.to_string(),
                                            menu.target_ids.clone(),
                                        ));
                                        close_menu = true;
                                    }
                                }
                            });
                    }

                    ui.separator();

                    // --- Section 2: Move / Re-genre ---
                    let filter_resp = ui.add(
                        egui::TextEdit::singleline(&mut menu.genre_input)
                            .hint_text(if in_place {
                                "Write genre tag... (type to filter)"
                            } else {
                                "Move to genre... (type to filter)"
                            })
                            .desired_width(265.0),
                    );
                    if menu.just_opened && !menu.playlist_picker_open {
                        filter_resp.request_focus();
                    }

                    if !filtered.is_empty() && !menu.playlist_picker_open {
                        if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                            menu.genre_highlighted_idx =
                                (menu.genre_highlighted_idx + 1).min(filtered.len() - 1);
                        }
                        if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                            menu.genre_highlighted_idx =
                                menu.genre_highlighted_idx.saturating_sub(1);
                        }
                    }

                    let pressed_enter = ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && (filter_resp.has_focus() || filter_resp.lost_focus());
                    if pressed_enter {
                        let chosen = if let Some(g) = filtered.get(menu.genre_highlighted_idx) {
                            Some(g.clone())
                        } else if !menu.genre_input.trim().is_empty() {
                            Some(menu.genre_input.trim().to_string())
                        } else {
                            None
                        };
                        if let Some(chosen_genre) = chosen {
                            apply_sonic_genre_reassignment(
                                &menu.target_ids,
                                &chosen_genre,
                                config,
                                audio,
                                engine,
                                state,
                            );
                            outcome.config_changed = true;
                            close_menu = true;
                        }
                    }

                    ui.add_space(3.0);
                    egui::Frame::none()
                        .fill(bg_elevated())
                        .stroke(Stroke::new(1.0_f32, border_subtle()))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::same(4.0))
                        .show(ui, |ui| {
                            ui.set_min_width(260.0);
                            if filtered.is_empty() {
                                let custom = menu.genre_input.trim();
                                if custom.is_empty() {
                                    ui.label(
                                        RichText::new("No genres available").color(text_muted()),
                                    );
                                } else {
                                    let custom_btn_lbl = if in_place {
                                        format!("+ Write Tag '{custom}'")
                                    } else {
                                        format!("+ Create & Move to '{custom}'")
                                    };
                                    if ui
                                        .button(
                                            RichText::new(custom_btn_lbl)
                                                .strong()
                                                .color(accent_emerald()),
                                        )
                                        .clicked()
                                    {
                                        apply_sonic_genre_reassignment(
                                            &menu.target_ids,
                                            custom,
                                            config,
                                            audio,
                                            engine,
                                            state,
                                        );
                                        outcome.config_changed = true;
                                        close_menu = true;
                                    }
                                }
                            } else {
                                ScrollArea::vertical()
                                    .id_salt("sonic_ctx_genre_scroll")
                                    .max_height(155.0)
                                    .show(ui, |ui| {
                                        for (idx, g) in filtered.iter().enumerate() {
                                            let is_recent = needle.is_empty()
                                                && config
                                                    .recent_assigned_genres
                                                    .iter()
                                                    .any(|r| r.eq_ignore_ascii_case(g));
                                            let label = if is_recent {
                                                format!("* {g}")
                                            } else {
                                                g.clone()
                                            };
                                            let selected = idx == menu.genre_highlighted_idx;
                                            let col = genre_color(g);
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    RichText::new(label).size(12.0).color(col),
                                                )
                                                .clicked()
                                            {
                                                apply_sonic_genre_reassignment(
                                                    &menu.target_ids,
                                                    g,
                                                    config,
                                                    audio,
                                                    engine,
                                                    state,
                                                );
                                                outcome.config_changed = true;
                                                close_menu = true;
                                            }
                                        }
                                    });
                            }
                        });

                    ui.separator();

                    // --- Section 3: DJ & Tag Utilities ---
                    if ui.selectable_label(false, "Edit All Tags...").clicked() {
                        outcome.edit_tags_track_ids = menu.target_ids.clone();
                        close_menu = true;
                    }

                    let is_playing = audio.current_track_id() == Some(menu.primary_track_id);
                    let nd_pct = config.needle_drop_percent.clamp(5, 80);
                    let play_lbl = if is_playing {
                        "Stop Preview".to_string()
                    } else if config.sonic_map_needle_drop {
                        format!("Play Preview ({nd_pct}% Drop)")
                    } else {
                        "Play Preview".to_string()
                    };
                    if ui.selectable_label(false, play_lbl).clicked() {
                        if is_playing {
                            audio.stop();
                        } else {
                            audio.play_track(
                                menu.primary_track_id,
                                Path::new(&menu.primary_path),
                                menu.primary_duration,
                                config.sonic_map_needle_drop,
                            );
                        }
                        close_menu = true;
                    }

                    if ui
                        .selectable_label(false, "Focus & Show Sonic Neighbors")
                        .clicked()
                    {
                        state.focused_track_id = Some(menu.primary_track_id);
                        close_menu = true;
                    }

                    if ui
                        .selectable_label(false, "Lock Filter (+/- 4 BPM & Harmonic Key)")
                        .clicked()
                    {
                        state.focused_track_id = Some(menu.primary_track_id);
                        state.bpm_window = Some(4.0);
                        state.key_match_only = true;
                        state.show_toast("Locked map filter to +/-4 BPM & harmonic key match");
                        close_menu = true;
                    }

                    if ui.selectable_label(false, "Locate in LIBRARY").clicked() {
                        let name = Path::new(&menu.primary_path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&menu.primary_label)
                            .to_string();
                        outcome.locate_in_library = Some(name);
                        close_menu = true;
                    }

                    if let Some(parent) = Path::new(&menu.primary_path).parent() {
                        if ui.selectable_label(false, "Show in Explorer").clicked() {
                            open_in_explorer(parent);
                            close_menu = true;
                        }
                    }

                    if ui.selectable_label(false, "Copy File Path").clicked() {
                        ctx.copy_text(menu.primary_path.clone());
                        state.show_toast("Copied file path to clipboard");
                        close_menu = true;
                    }

                    ui.separator();

                    // --- Section 4: AI & Audio Analysis ---
                    let analyze_genre_lbl = if menu.target_ids.len() > 1 {
                        format!("Analyze Genre ({} tracks)", menu.target_ids.len())
                    } else {
                        "Analyze Genre".to_string()
                    };
                    if ui.selectable_label(false, analyze_genre_lbl).clicked() {
                        outcome.analyze_genre_track_ids = menu.target_ids.clone();
                        close_menu = true;
                    }

                    let analyze_ai_lbl = if menu.target_ids.len() > 1 {
                        format!("Analyze for AI ({} tracks)", menu.target_ids.len())
                    } else {
                        "Analyze for AI".to_string()
                    };
                    if ui.selectable_label(false, analyze_ai_lbl).clicked() {
                        outcome.analyze_ai_track_ids = menu.target_ids.clone();
                        close_menu = true;
                    }

                    if in_place {
                        if ui.selectable_label(false, "Tag Comment [AI?]").clicked() {
                            if let Some(playing_id) = audio.current_track_id() {
                                if menu.target_ids.contains(&playing_id) {
                                    audio.stop();
                                }
                            }
                            engine.send(EngineCommand::TagTracksAsAi {
                                track_ids: menu.target_ids.clone(),
                            });
                            state.show_toast(format!(
                                "Tagged {} track(s) with [AI?]",
                                menu.target_ids.len()
                            ));
                            close_menu = true;
                        }
                    } else if config.output_dir.is_some()
                        && ui.selectable_label(false, "Move to AI_GENERATED").clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if menu.target_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::MoveTracksToAiFolder {
                            track_ids: menu.target_ids.clone(),
                        });
                        state.show_toast(format!(
                            "Moving {} track(s) to AI_GENERATED",
                            menu.target_ids.len()
                        ));
                        close_menu = true;
                    }

                    let loops_lbl = if in_place {
                        "Tag as LOOPS"
                    } else {
                        "Move to LOOPS"
                    };
                    if (in_place || config.output_dir.is_some())
                        && ui.selectable_label(false, loops_lbl).clicked()
                    {
                        if let Some(playing_id) = audio.current_track_id() {
                            if menu.target_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::MoveTracksToLoops {
                            track_ids: menu.target_ids.clone(),
                        });
                        state.show_toast(if in_place {
                            format!("Tagged {} track(s) as LOOPS", menu.target_ids.len())
                        } else {
                            format!("Moving {} track(s) to LOOPS\\", menu.target_ids.len())
                        });
                        close_menu = true;
                    }

                    ui.separator();

                    // --- Section 5: Delete ---
                    if ui.selectable_label(false, "Move to Recycle Bin").clicked() {
                        if let Some(playing_id) = audio.current_track_id() {
                            if menu.target_ids.contains(&playing_id) {
                                audio.stop();
                            }
                        }
                        engine.send(EngineCommand::DeleteTracks {
                            ids: menu.target_ids.clone(),
                            permanent: false,
                        });
                        if let Some(fid) = state.focused_track_id {
                            if menu.target_ids.contains(&fid) {
                                state.focused_track_id = None;
                            }
                        }
                        state
                            .lasso_selected_ids
                            .retain(|id| !menu.target_ids.contains(id));
                        state.show_toast(format!(
                            "Moved {} track(s) to Recycle Bin",
                            menu.target_ids.len()
                        ));
                        close_menu = true;
                    }

                    if ui
                        .selectable_label(
                            false,
                            RichText::new("Delete Permanently...").color(accent_red()),
                        )
                        .clicked()
                    {
                        state.confirm_permanent_ids = Some(menu.target_ids.clone());
                        close_menu = true;
                    }
                });
        });

    if !menu.just_opened
        && ctx.input(|i| i.pointer.any_click())
        && !area_resp.response.contains_pointer()
    {
        close_menu = true;
    }

    if !close_menu {
        menu.just_opened = false;
        state.context_menu = Some(menu);
    }
}

fn render_sonic_permanent_delete_modal(
    ctx: &egui::Context,
    state: &mut SonicMapViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) {
    let Some(ids) = state.confirm_permanent_ids.clone() else {
        return;
    };
    let mut keep_open = true;
    let mut confirmed = false;

    egui::Window::new("Confirm Permanent Delete")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!(
                    "Are you sure you want to PERMANENTLY delete {} track(s)?",
                    ids.len()
                ))
                .strong()
                .color(accent_red()),
            );
            ui.label("Files will bypass the Windows Recycle Bin and cannot be recovered.");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .button(RichText::new("Yes, Delete Permanently").color(accent_red()))
                    .clicked()
                {
                    confirmed = true;
                    keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    keep_open = false;
                }
            });
        });

    if confirmed {
        if let Some(playing_id) = audio.current_track_id() {
            if ids.contains(&playing_id) {
                audio.stop();
            }
        }
        engine.send(EngineCommand::DeleteTracks {
            ids: ids.clone(),
            permanent: true,
        });
        if let Some(fid) = state.focused_track_id {
            if ids.contains(&fid) {
                state.focused_track_id = None;
            }
        }
        state.lasso_selected_ids.retain(|id| !ids.contains(id));
        state.show_toast(format!("Permanently deleted {} track(s)", ids.len()));
    }

    if !keep_open {
        state.confirm_permanent_ids = None;
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_in_polygon_and_color_modes_handle_edge_cases() {
        let square = vec![
            Pos2::new(10.0, 10.0),
            Pos2::new(110.0, 10.0),
            Pos2::new(110.0, 110.0),
            Pos2::new(10.0, 110.0),
        ];
        assert!(point_in_polygon(Pos2::new(50.0, 50.0), &square));
        assert!(!point_in_polygon(Pos2::new(5.0, 50.0), &square));
        assert!(!point_in_polygon(Pos2::new(150.0, 50.0), &square));
        assert!(!point_in_polygon(Pos2::new(50.0, 50.0), &square[..2]));

        let loud_bassy = SonicFeatures {
            energy: 0.95,
            sub_bass: 0.92,
            kick_punch: 0.90,
            organic_score: 0.08,
            ..SonicFeatures::default()
        };
        let gentle_organic = SonicFeatures {
            energy: 0.15,
            sub_bass: 0.10,
            kick_punch: 0.05,
            organic_score: 0.92,
            ..SonicFeatures::default()
        };
        let c_bassy = sonic_energy_color(&loud_bassy, false);
        let c_gentle = sonic_energy_color(&gentle_organic, false);
        // Red/orange dominant on loud bassy tracks; blue/violet dominant on gentle organic tracks
        assert!(c_bassy.r() > c_bassy.b());
        assert!(c_gentle.b() > c_gentle.r());

        let c_none = bpm_heatmap_color(None, false);
        let c_fast = bpm_heatmap_color(Some(174.0), true);
        assert_ne!(c_none, c_fast);

        let k8a = parse_camelot_key("8A");
        let k8b = parse_camelot_key("8B");
        let k5a = parse_camelot_key("5A");
        assert_ne!(
            key_match_color(k8a, k8a, false),
            key_match_color(k8a, k5a, false)
        );
        assert_ne!(
            key_match_color(k8a, k8b, false),
            key_match_color(k8a, k5a, false)
        );
    }
}
