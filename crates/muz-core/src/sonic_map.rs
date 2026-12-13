use std::collections::{BTreeMap, HashMap};
use std::f32::consts::PI;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use anyhow::Result;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::audio_dsp::{decode_audio_core_window, resample_mono, TARGET_SAMPLE_RATE};
use crate::db::CatalogDb;
use crate::events::{EngineEvent, TaskKind, TaskProgress};
use crate::genre::GenreEngine;
use crate::regene::{is_model_installed, DiscogsEffNetAnalyzer};

pub const SONIC_ANALYZER_VERSION: u32 = 1;
const FEATURE_VEC_DIM: usize = 50;
const STYLE_PROJ_BINS: usize = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SonicFeatures {
    pub sub_bass: f32,
    pub bass_body: f32,
    pub low_mid: f32,
    pub high_mid: f32,
    pub presence: f32,
    pub air_shimmer: f32,
    pub kick_punch: f32,
    pub percussive_ratio: f32,
    pub energy: f32,
    pub dynamic_range: f32,
    pub spectral_centroid: f32,
    pub spectral_flatness: f32,
    pub organic_score: f32,
    pub harmonic_brightness: f32,
    pub chroma: [f32; 12],
    pub estimated_bpm: Option<f32>,
    pub estimated_key: Option<String>,
    pub style_top_k: Vec<(u16, f32)>,
    pub used_neural_fusion: bool,
}

impl Default for SonicFeatures {
    fn default() -> Self {
        Self {
            sub_bass: 0.0,
            bass_body: 0.0,
            low_mid: 0.0,
            high_mid: 0.0,
            presence: 0.0,
            air_shimmer: 0.0,
            kick_punch: 0.0,
            percussive_ratio: 0.0,
            energy: 0.0,
            dynamic_range: 0.0,
            spectral_centroid: 0.0,
            spectral_flatness: 0.0,
            organic_score: 0.5,
            harmonic_brightness: 0.5,
            chroma: [0.0; 12],
            estimated_bpm: None,
            estimated_key: None,
            style_top_k: Vec::new(),
            used_neural_fusion: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SonicMapPoint {
    pub track_id: i64,
    pub file_path: String,
    pub file_name: String,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub genre: String,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub duration_secs: Option<f64>,
    pub features: SonicFeatures,
    pub galaxy_x: f32,
    pub galaxy_y: f32,
    pub file_mtime: Option<i64>,
    pub analyzer_version: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SonicMapBuildSummary {
    pub total_candidates: usize,
    pub analyzed: usize,
    pub skipped_cached: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub layout_points: usize,
    pub used_neural_fusion: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CamelotKey {
    pub number: u8,
    pub letter: char,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyMatchLevel {
    Exact,
    Adjacent,
    EnergyBoost,
    Clash,
}

pub fn format_camelot(k: CamelotKey) -> String {
    format!("{}{}", k.number, k.letter)
}

// Pitch class C(0)..B(11) to Camelot number
const MAJOR_TO_CAMELOT: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
const MINOR_TO_CAMELOT: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];

// Krumhansl-Schmuckler key profiles (C..B)
const KS_MAJOR_PROFILE: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KS_MINOR_PROFILE: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// Parses Camelot (`8A`, `11B`), Open Key (`1m`, `8d`), and standard key notation (`Am`, `F#m`, `Bb maj`).
pub fn parse_camelot_key(raw: &str) -> Option<CamelotKey> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let cleaned = trimmed.replace([' ', '-', '_'], "");
    let lower = cleaned.to_ascii_lowercase();

    // 1. Direct Camelot (`1a`..`12b`, including zero-padded `08a`)
    if let Some(last) = lower.chars().last() {
        if last == 'a' || last == 'b' {
            let num_part = &lower[..lower.len() - 1];
            if let Ok(num) = num_part.parse::<u8>() {
                if (1..=12).contains(&num) {
                    return Some(CamelotKey {
                        number: num,
                        letter: last.to_ascii_uppercase(),
                    });
                }
            }
        }
        // 2. Open Key (`1m`..`12d`)
        if last == 'm' || last == 'd' {
            let num_part = &lower[..lower.len() - 1];
            if !num_part.is_empty() && num_part.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(open_num) = num_part.parse::<u8>() {
                    if (1..=12).contains(&open_num) {
                        let cam_num = ((open_num - 1 + 7) % 12) + 1;
                        let letter = if last == 'd' { 'B' } else { 'A' };
                        return Some(CamelotKey {
                            number: cam_num,
                            letter,
                        });
                    }
                }
            }
        }
    }

    // 3. Standard musical key (`Am`, `A minor`, `F#m`, `Gb min`, `Bb`, `Cmaj`, etc.)
    let mut chars = lower.chars().peekable();
    let base_pc: i32 = match chars.next()? {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };

    let mut accidental = 0i32;
    let mut consumed = 1usize;
    if let Some(&next) = chars.peek() {
        match next {
            '#' | '♯' => {
                accidental = 1;
                consumed += next.len_utf8();
            }
            'b' | '♭' => {
                accidental = -1;
                consumed += next.len_utf8();
            }
            _ => {}
        }
    }

    let pc = (base_pc + accidental).rem_euclid(12) as usize;
    let suffix = &lower[consumed..];

    let is_minor = if suffix.is_empty()
        || suffix == "maj"
        || suffix == "major"
        || suffix == "dur"
        || suffix == "majeur"
    {
        false
    } else if suffix == "m"
        || suffix == "min"
        || suffix == "minor"
        || suffix == "moll"
        || suffix == "mineur"
    {
        true
    } else {
        return None;
    };

    if is_minor {
        Some(CamelotKey {
            number: MINOR_TO_CAMELOT[pc],
            letter: 'A',
        })
    } else {
        Some(CamelotKey {
            number: MAJOR_TO_CAMELOT[pc],
            letter: 'B',
        })
    }
}

pub fn camelot_compatibility(a: CamelotKey, b: CamelotKey) -> KeyMatchLevel {
    if a == b {
        return KeyMatchLevel::Exact;
    }
    if a.number == b.number && a.letter != b.letter {
        return KeyMatchLevel::Adjacent;
    }
    if a.letter == b.letter {
        let diff = (b.number as i32 - a.number as i32).rem_euclid(12);
        if diff == 1 || diff == 11 {
            return KeyMatchLevel::Adjacent;
        }
        if diff == 2 || diff == 7 {
            return KeyMatchLevel::EnergyBoost;
        }
    }
    KeyMatchLevel::Clash
}

fn sanitize01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn pearson_corr(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    let mean_a = a.iter().sum::<f32>() / 12.0;
    let mean_b = b.iter().sum::<f32>() / 12.0;
    let mut num = 0.0f32;
    let mut da2 = 0.0f32;
    let mut db2 = 0.0f32;
    for i in 0..12 {
        let da = a[i] - mean_a;
        let db = b[i] - mean_b;
        num += da * db;
        da2 += da * da;
        db2 += db * db;
    }
    let denom = (da2 * db2).sqrt();
    if denom > 1e-8 {
        num / denom
    } else {
        0.0
    }
}

fn estimate_bpm_from_onset_envelope(onset_env: &[f32], frame_rate_hz: f32) -> Option<f32> {
    if onset_env.len() < 40 || frame_rate_hz <= 1.0 {
        return None;
    }

    let mean = onset_env.iter().sum::<f32>() / onset_env.len() as f32;
    let centered: Vec<f32> = onset_env.iter().map(|&v| v - mean).collect();
    let var: f32 = centered.iter().map(|v| v * v).sum();
    if var <= 1e-6 {
        return None;
    }

    let min_lag = ((60.0 / 185.0) * frame_rate_hz).floor().max(2.0) as usize;
    let max_lag = ((60.0 / 65.0) * frame_rate_hz).ceil() as usize;
    let max_lag = max_lag.min(centered.len() / 2);
    if max_lag <= min_lag + 2 {
        return None;
    }

    let mut best_score = f32::NEG_INFINITY;
    let mut best_raw_corr = 0.0f32;
    let mut best_bpm = 0.0f32;

    for lag in min_lag..=max_lag {
        let count = centered.len() - lag;
        if count < 12 {
            continue;
        }
        let mut dot = 0.0f32;
        let mut e1 = 0.0f32;
        let mut e2 = 0.0f32;
        for i in 0..count {
            let x = centered[i];
            let y = centered[i + lag];
            dot += x * y;
            e1 += x * x;
            e2 += y * y;
        }
        let denom = (e1 * e2).sqrt();
        if denom <= 1e-7 {
            continue;
        }
        let corr = dot / denom;
        let bpm = (60.0 * frame_rate_hz) / lag as f32;
        // Mild tempo prior centered around 122 BPM to discourage half/double-time drift
        let dist = (bpm - 122.0) / 42.0;
        let prior = (-0.35 * dist * dist).exp();
        let weighted = corr * (0.72 + 0.28 * prior);
        if weighted > best_score {
            best_score = weighted;
            best_raw_corr = corr;
            best_bpm = bpm;
        }
    }

    if best_raw_corr >= 0.14 && (65.0..=185.0).contains(&best_bpm) {
        Some((best_bpm * 10.0).round() / 10.0)
    } else {
        None
    }
}

/// Extracts Elemental Audio DNA, Camelot key, and onset BPM from mono audio samples.
pub fn extract_sonic_features_from_samples(samples: &[f32], sample_rate: u32) -> SonicFeatures {
    if samples.len() < 512 || sample_rate < 4_000 {
        return SonicFeatures::default();
    }

    let fft_size = if sample_rate >= 32_000 { 2048 } else { 1024 };
    let hop = fft_size / 2;
    if samples.len() < fft_size {
        return SonicFeatures::default();
    }

    let window: Vec<f32> = (0..fft_size)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / fft_size as f32).cos()))
        .collect();
    let win_energy_sum: f32 = window.iter().map(|w| w * w).sum::<f32>().max(1.0);

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let n_bins = fft_size / 2 + 1;
    let bin_hz = sample_rate as f32 / fft_size as f32;

    let num_frames = (samples.len() - fft_size) / hop + 1;
    if num_frames == 0 {
        return SonicFeatures::default();
    }

    let mut fft_buf = vec![Complex::new(0.0f32, 0.0f32); fft_size];
    let mut prev_mag = vec![0.0f32; n_bins];

    let mut band_energy_sum = [0.0f64; 6];
    let mut total_spec_power = 0.0f64;
    let mut centroid_num = 0.0f64;
    let mut centroid_den = 0.0f64;
    let mut flatness_sum = 0.0f64;
    let mut flatness_frames = 0usize;

    let mut frame_rms_dbs: Vec<f32> = Vec::with_capacity(num_frames);
    let mut low_flux_ratios: Vec<f32> = Vec::with_capacity(num_frames);
    let mut broadband_flux_ratios: Vec<f32> = Vec::with_capacity(num_frames);
    let mut onset_env: Vec<f32> = Vec::with_capacity(num_frames);
    let mut chroma_sum = [0.0f64; 12];

    for f_idx in 0..num_frames {
        let start = f_idx * hop;
        let mut time_sq_sum = 0.0f32;
        for i in 0..fft_size {
            let s = samples[start + i];
            time_sq_sum += s * s;
            fft_buf[i] = Complex::new(s * window[i], 0.0);
        }
        let rms = (time_sq_sum / fft_size as f32).sqrt().max(1e-7);
        frame_rms_dbs.push(20.0 * rms.log10());

        fft.process(&mut fft_buf);

        let mut frame_low_flux = 0.0f32;
        let mut frame_low_mag = 0.0f32;
        let mut frame_total_flux = 0.0f32;
        let mut frame_total_mag = 0.0f32;
        let mut log_power_sum = 0.0f64;
        let mut arith_power_sum = 0.0f64;
        let mut flat_bins = 0usize;

        for (b, c) in fft_buf.iter().take(n_bins).enumerate() {
            let freq = b as f32 * bin_hz;
            // Normalized two-sided bin power adjusted for Hann window energy
            let scale = if b == 0 || b == n_bins - 1 { 1.0 } else { 2.0 };
            let pow = ((c.re * c.re + c.im * c.im) * scale / (fft_size as f32 * win_energy_sum))
                .max(0.0);
            let mag = pow.sqrt();

            if f_idx > 0 {
                let pos_diff = (mag - prev_mag[b]).max(0.0);
                frame_total_flux += pos_diff;
                frame_total_mag += mag;
                if (40.0..=220.0).contains(&freq) {
                    frame_low_flux += pos_diff;
                    frame_low_mag += mag;
                }
            }
            prev_mag[b] = mag;

            if (20.0..=16_000.0).contains(&freq) {
                let pf = pow as f64;
                total_spec_power += pf;
                if freq < 80.0 {
                    band_energy_sum[0] += pf;
                } else if freq < 250.0 {
                    band_energy_sum[1] += pf;
                } else if freq < 800.0 {
                    band_energy_sum[2] += pf;
                } else if freq < 3200.0 {
                    band_energy_sum[3] += pf;
                } else if freq < 6500.0 {
                    band_energy_sum[4] += pf;
                } else {
                    band_energy_sum[5] += pf;
                }

                centroid_num += (freq as f64) * pf;
                centroid_den += pf;

                if (100.0..=12_000.0).contains(&freq) {
                    log_power_sum += (pf + 1e-18).ln();
                    arith_power_sum += pf + 1e-18;
                    flat_bins += 1;
                }
            }

            if (65.0..=2000.0).contains(&freq) {
                let midi_float = 69.0 + 12.0 * (freq / 440.0).log2();
                let midi = midi_float.round() as i32;
                let pc = midi.rem_euclid(12) as usize;
                chroma_sum[pc] += pow as f64;
            }
        }

        if f_idx > 0 && frame_total_mag > 1e-6 {
            broadband_flux_ratios.push((frame_total_flux / frame_total_mag).clamp(0.0, 2.0));
            onset_env.push(frame_total_flux + frame_low_flux * 1.35);
            if frame_low_mag > 1e-6 {
                low_flux_ratios.push((frame_low_flux / frame_low_mag).clamp(0.0, 2.0));
            } else {
                low_flux_ratios.push(0.0);
            }
        }

        if flat_bins > 8 && arith_power_sum > 1e-12 {
            let geom = (log_power_sum / flat_bins as f64).exp();
            let arith = arith_power_sum / flat_bins as f64;
            flatness_sum += (geom / arith).clamp(0.0, 1.0);
            flatness_frames += 1;
        }
    }

    // Overall loudness & dynamic range
    let mean_sq = samples.iter().map(|&s| (s * s) as f64).sum::<f64>() / samples.len() as f64;
    let total_rms_db = 10.0 * mean_sq.max(1e-12).log10();
    let energy = sanitize01(((total_rms_db + 30.0) / 25.0) as f32);

    let dynamic_range = if frame_rms_dbs.len() >= 10 {
        let mut sorted_db = frame_rms_dbs.clone();
        sorted_db.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p20 = sorted_db[(sorted_db.len() * 20) / 100];
        let p95 = sorted_db[(sorted_db.len() * 95) / 100];
        let spread = (p95 - p20).max(0.0);
        sanitize01((spread - 2.0) / 18.0)
    } else {
        0.25
    };

    // Normalized relative spectral band strengths
    let signal_presence = sanitize01(((total_rms_db + 52.0) / 18.0) as f32);
    let band_ratios: [f32; 6] = if total_spec_power > 1e-15 {
        let mut vals = [0.0f32; 6];
        for (i, &b_sum) in band_energy_sum.iter().enumerate() {
            let rel = (b_sum / total_spec_power).max(1e-6);
            // Map log10 ratio [-4.2 .. -0.35] smoothly to [0..1]
            let log_rel = ((rel.log10() + 4.2) / 3.85).clamp(0.0, 1.0) as f32;
            vals[i] = sanitize01(log_rel * (0.25 + 0.75 * signal_presence));
        }
        vals
    } else {
        [0.0; 6]
    };

    // Percussive & Kick punch from onset flux statistics
    let percussive_ratio = if !broadband_flux_ratios.is_empty() {
        let mean_flux =
            broadband_flux_ratios.iter().sum::<f32>() / broadband_flux_ratios.len() as f32;
        sanitize01(mean_flux * 2.1 * signal_presence)
    } else {
        0.0
    };

    let kick_punch = if low_flux_ratios.len() >= 8 {
        let mut sorted = low_flux_ratios.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = sorted[sorted.len() / 2];
        let p95 = sorted[(sorted.len() * 95) / 100];
        let transient_contrast = (p95 - median).max(0.0);
        let mean_low = low_flux_ratios.iter().sum::<f32>() / low_flux_ratios.len() as f32;
        // Weight punch by presence of sub/bass body so purely high-hat tracks don't score high kick punch
        let bass_gate = (0.30 + 0.70 * band_ratios[0].max(band_ratios[1])).clamp(0.0, 1.0);
        sanitize01((transient_contrast * 1.9 + mean_low * 1.1) * bass_gate * signal_presence)
    } else {
        0.0
    };

    let spectral_centroid = if centroid_den > 1e-14 {
        let hz = (centroid_num / centroid_den) as f32;
        let log_hz = hz.max(150.0).log10();
        let min_log = 200.0_f32.log10();
        let max_log = 7000.0_f32.log10();
        sanitize01((log_hz - min_log) / (max_log - min_log))
    } else {
        0.5
    };

    let spectral_flatness = if flatness_frames > 0 {
        sanitize01(((flatness_sum / flatness_frames as f64) as f32) * 1.6)
    } else {
        0.0
    };

    // Normalize 12-bin chroma + estimate key and major/minor harmonic brightness
    let mut chroma = [0.0f32; 12];
    let chroma_norm = chroma_sum
        .iter()
        .map(|&v| v * v)
        .sum::<f64>()
        .sqrt();
    if chroma_norm > 1e-12 {
        for i in 0..12 {
            chroma[i] = sanitize01((chroma_sum[i] / chroma_norm) as f32);
        }
    }

    let (estimated_key, harmonic_brightness) = if chroma_norm > 1e-12 {
        let mut best_major_corr = f32::NEG_INFINITY;
        let mut best_major_pc = 0usize;
        let mut best_minor_corr = f32::NEG_INFINITY;
        let mut best_minor_pc = 0usize;

        for pc in 0..12 {
            let mut rot = [0.0f32; 12];
            for step in 0..12 {
                rot[step] = chroma[(pc + step) % 12];
            }
            let maj = pearson_corr(&rot, &KS_MAJOR_PROFILE);
            if maj > best_major_corr {
                best_major_corr = maj;
                best_major_pc = pc;
            }
            let min = pearson_corr(&rot, &KS_MINOR_PROFILE);
            if min > best_minor_corr {
                best_minor_corr = min;
                best_minor_pc = pc;
            }
        }

        let key = if best_major_corr >= best_minor_corr {
            CamelotKey {
                number: MAJOR_TO_CAMELOT[best_major_pc],
                letter: 'B',
            }
        } else {
            CamelotKey {
                number: MINOR_TO_CAMELOT[best_minor_pc],
                letter: 'A',
            }
        };
        let maj_diff = best_major_corr - best_minor_corr;
        let brightness = sanitize01(0.5 + maj_diff * 1.5 + (band_ratios[5] - band_ratios[0]) * 0.12);
        (Some(format_camelot(key)), brightness)
    } else {
        (None, 0.5)
    };

    let organic_score = sanitize01(
        0.34 * dynamic_range
            + 0.24 * (1.0 - band_ratios[0])
            + 0.22 * (1.0 - spectral_flatness)
            + 0.20 * (1.0 - kick_punch),
    );

    let frame_rate_hz = sample_rate as f32 / hop as f32;
    let estimated_bpm = if (samples.len() as f32 / sample_rate as f32) >= 3.0 {
        estimate_bpm_from_onset_envelope(&onset_env, frame_rate_hz)
    } else {
        None
    };

    SonicFeatures {
        sub_bass: band_ratios[0],
        bass_body: band_ratios[1],
        low_mid: band_ratios[2],
        high_mid: band_ratios[3],
        presence: band_ratios[4],
        air_shimmer: band_ratios[5],
        kick_punch,
        percussive_ratio,
        energy,
        dynamic_range,
        spectral_centroid,
        spectral_flatness,
        organic_score,
        harmonic_brightness,
        chroma,
        estimated_bpm,
        estimated_key,
        style_top_k: Vec::new(),
        used_neural_fusion: false,
    }
}

/// Decodes a track's core 30-second body window and computes Elemental Audio DNA
/// (plus optional Discogs-EffNet400 neural style fusion when provided).
pub fn extract_sonic_features_from_file(
    path: &Path,
    effnet: Option<&DiscogsEffNetAnalyzer>,
) -> Result<SonicFeatures> {
    let (samples, sr, _dur) = decode_audio_core_window(path, 30.0)?;
    let mut features = extract_sonic_features_from_samples(&samples, sr);

    if let Some(analyzer) = effnet {
        let samples_16k = resample_mono(&samples, sr, TARGET_SAMPLE_RATE);
        if let Ok(profile) = analyzer.extract_style_profile_from_16k(&samples_16k, 8) {
            if !profile.is_empty() {
                features.style_top_k = profile;
                features.used_neural_fusion = true;
            }
        }
    }

    Ok(features)
}

#[inline]
fn hash_proj_pair(class_idx: u16, bin: usize) -> f32 {
    let mut x = (class_idx as u32).wrapping_mul(0x9E37_79B9)
        ^ (bin as u32).wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    x = x.wrapping_mul(0xC2B2_AE35);
    x ^= x >> 16;
    if (x & 1) == 0 {
        1.0
    } else {
        -1.0
    }
}

/// Builds a deterministic weighted 50-D vector for similarity & 2D projection.
pub fn feature_vector(f: &SonicFeatures) -> Vec<f32> {
    let mut v = Vec::with_capacity(FEATURE_VEC_DIM);
    v.push(f.sub_bass * 1.45);
    v.push(f.bass_body * 1.35);
    v.push(f.low_mid * 0.90);
    v.push(f.high_mid * 0.85);
    v.push(f.presence * 0.95);
    v.push(f.air_shimmer * 1.30);
    v.push(f.kick_punch * 1.45);
    v.push(f.percussive_ratio * 1.05);
    v.push(f.energy * 1.35);
    v.push(f.dynamic_range * 1.00);
    v.push(f.spectral_centroid * 1.25);
    v.push(f.spectral_flatness * 0.85);
    v.push(f.organic_score * 1.35);
    v.push(f.harmonic_brightness * 1.15);

    for &c in &f.chroma {
        v.push(c * 0.45);
    }

    let mut proj = [0.0f32; STYLE_PROJ_BINS];
    if f.used_neural_fusion && !f.style_top_k.is_empty() {
        let scale = 1.0 / (STYLE_PROJ_BINS as f32).sqrt();
        for &(class_idx, weight) in &f.style_top_k {
            let w = weight.clamp(0.0, 1.0);
            for (b, slot) in proj.iter_mut().enumerate() {
                *slot += w * hash_proj_pair(class_idx, b) * scale * 2.2;
            }
        }
    }
    v.extend_from_slice(&proj);
    v
}

/// Computes perceptual sonic similarity in `[0.0, 1.0]`.
pub fn sonic_similarity(a: &SonicFeatures, b: &SonicFeatures) -> f32 {
    let va = [
        a.sub_bass * 1.4,
        a.bass_body * 1.3,
        a.low_mid * 0.9,
        a.high_mid * 0.85,
        a.presence * 0.95,
        a.air_shimmer * 1.25,
        a.kick_punch * 1.45,
        a.percussive_ratio * 1.05,
        a.energy * 1.3,
        a.dynamic_range * 1.0,
        a.spectral_centroid * 1.2,
        a.spectral_flatness * 0.8,
        a.organic_score * 1.3,
        a.harmonic_brightness * 1.15,
    ];
    let vb = [
        b.sub_bass * 1.4,
        b.bass_body * 1.3,
        b.low_mid * 0.9,
        b.high_mid * 0.85,
        b.presence * 0.95,
        b.air_shimmer * 1.25,
        b.kick_punch * 1.45,
        b.percussive_ratio * 1.05,
        b.energy * 1.3,
        b.dynamic_range * 1.0,
        b.spectral_centroid * 1.2,
        b.spectral_flatness * 0.8,
        b.organic_score * 1.3,
        b.harmonic_brightness * 1.15,
    ];

    let mut sq_dist = 0.0f32;
    let mut max_sq = 0.0f32;
    for i in 0..va.len() {
        let d = va[i] - vb[i];
        sq_dist += d * d;
        max_sq += 1.5;
    }
    let elem_sim = (1.0 - (sq_dist / max_sq).sqrt()).clamp(0.0, 1.0);

    // Circular pitch-class chroma cosine similarity
    let mut c_dot = 0.0f32;
    let mut c_a = 0.0f32;
    let mut c_b = 0.0f32;
    for i in 0..12 {
        c_dot += a.chroma[i] * b.chroma[i];
        c_a += a.chroma[i] * a.chroma[i];
        c_b += b.chroma[i] * b.chroma[i];
    }
    let chroma_sim = if c_a > 1e-8 && c_b > 1e-8 {
        (c_dot / (c_a * c_b).sqrt()).clamp(0.0, 1.0)
    } else {
        0.5
    };

    if !a.style_top_k.is_empty() && !b.style_top_k.is_empty() {
        let mut s_dot = 0.0f32;
        let mut s_a = 0.0f32;
        let mut s_b = 0.0f32;
        for &(idx, w) in &a.style_top_k {
            s_a += w * w;
            if let Some(&(_, wb)) = b.style_top_k.iter().find(|&&(j, _)| j == idx) {
                s_dot += w * wb;
            }
        }
        for &(_, w) in &b.style_top_k {
            s_b += w * w;
        }
        let style_sim = if s_a > 1e-8 && s_b > 1e-8 {
            (s_dot / (s_a * s_b).sqrt()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        sanitize01(0.55 * elem_sim + 0.12 * chroma_sim + 0.33 * style_sim)
    } else {
        sanitize01(0.84 * elem_sim + 0.16 * chroma_sim)
    }
}

pub fn find_sonic_neighbors(
    points: &[SonicMapPoint],
    focus_idx: usize,
    k: usize,
) -> Vec<(usize, f32)> {
    if focus_idx >= points.len() || k == 0 {
        return Vec::new();
    }
    let target = &points[focus_idx].features;
    let mut scored: Vec<(usize, f32)> = points
        .iter()
        .enumerate()
        .filter(|&(idx, _)| idx != focus_idx)
        .map(|(idx, pt)| (idx, sonic_similarity(target, &pt.features)))
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(k);
    scored
}

fn sq_dist_slice(a: &[f32], b: &[f32]) -> f32 {
    let mut s = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        let d = x - y;
        s += d * d;
    }
    s
}

/// Computes deterministic 2D Sonic Galaxy coordinates in `[-0.95, 0.95]^2`
/// using standardized 2D PCA initialization + k-NN spring/spatial-hash force refinement.
pub fn compute_galaxy_layout(features: &[SonicFeatures]) -> Vec<(f32, f32)> {
    let n = features.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![(0.0, 0.0)];
    }
    if n == 2 {
        let a_org = features[0].organic_score;
        let b_org = features[1].organic_score;
        let (ax, bx) = if a_org >= b_org { (-0.45, 0.45) } else { (0.45, -0.45) };
        let a_en = features[0].energy + features[0].sub_bass;
        let b_en = features[1].energy + features[1].sub_bass;
        let (ay, by) = if a_en >= b_en { (0.35, -0.35) } else { (-0.35, 0.35) };
        return vec![(ax, ay), (bx, by)];
    }

    let raw_vecs: Vec<Vec<f32>> = features.iter().map(feature_vector).collect();
    let d = FEATURE_VEC_DIM;

    // 1. Z-score standardize columns
    let mut means = vec![0.0f64; d];
    for row in &raw_vecs {
        for (j, &val) in row.iter().enumerate() {
            means[j] += val as f64;
        }
    }
    for m in &mut means {
        *m /= n as f64;
    }

    let mut stds = vec![0.0f64; d];
    for row in &raw_vecs {
        for (j, &val) in row.iter().enumerate() {
            let diff = val as f64 - means[j];
            stds[j] += diff * diff;
        }
    }
    for s in &mut stds {
        *s = (*s / n as f64).sqrt();
    }

    let mut std_vecs: Vec<Vec<f32>> = Vec::with_capacity(n);
    for row in &raw_vecs {
        let mut srow = Vec::with_capacity(d);
        for (j, &val) in row.iter().enumerate() {
            let z = if stds[j] > 1e-6 {
                ((val as f64 - means[j]) / stds[j]).clamp(-3.0, 3.0) as f32
            } else {
                0.0
            };
            srow.push(z);
        }
        std_vecs.push(srow);
    }

    // 2. Covariance matrix (d x d)
    let mut cov = vec![0.0f64; d * d];
    let inv_n = 1.0 / n as f64;
    for row in &std_vecs {
        for i in 0..d {
            let ri = row[i] as f64;
            if ri == 0.0 {
                continue;
            }
            for j in i..d {
                cov[i * d + j] += ri * (row[j] as f64) * inv_n;
            }
        }
    }
    for i in 0..d {
        for j in 0..i {
            cov[i * d + j] = cov[j * d + i];
        }
    }

    // 3. Top-2 eigenvectors via power iteration + deflation
    let power_eig = |mat: &[f64]| -> Vec<f64> {
        let mut v = vec![0.0f64; d];
        for (i, slot) in v.iter_mut().enumerate() {
            *slot = ((i as f64 * 1.37 + 0.5).sin()) + 0.15;
        }
        let norm0 = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-9);
        for x in &mut v {
            *x /= norm0;
        }
        for _ in 0..60 {
            let mut next = vec![0.0f64; d];
            for i in 0..d {
                let mut acc = 0.0f64;
                for j in 0..d {
                    acc += mat[i * d + j] * v[j];
                }
                next[i] = acc;
            }
            let norm = next.iter().map(|x| x * x).sum::<f64>().sqrt();
            if norm <= 1e-12 {
                break;
            }
            for x in &mut next {
                *x /= norm;
            }
            v = next;
        }
        v
    };

    let pc1 = power_eig(&cov);
    // Rayleigh quotient + deflation
    let mut cov_pc1 = vec![0.0f64; d];
    for i in 0..d {
        let mut acc = 0.0f64;
        for j in 0..d {
            acc += cov[i * d + j] * pc1[j];
        }
        cov_pc1[i] = acc;
    }
    let lambda1: f64 = pc1.iter().zip(cov_pc1.iter()).map(|(a, b)| a * b).sum();
    let mut cov2 = cov;
    for i in 0..d {
        for j in 0..d {
            cov2[i * d + j] -= lambda1 * pc1[i] * pc1[j];
        }
    }
    let pc2 = power_eig(&cov2);

    // Project onto (pc1, pc2)
    let mut pos: Vec<[f32; 2]> = std_vecs
        .iter()
        .map(|row| {
            let x: f64 = row.iter().zip(pc1.iter()).map(|(&a, &b)| (a as f64) * b).sum();
            let y: f64 = row.iter().zip(pc2.iter()).map(|(&a, &b)| (a as f64) * b).sum();
            [x as f32, y as f32]
        })
        .collect();

    // Deterministic orientation:
    // X: Organic/Airy (left, negative) <-> Electronic/Dense (right, positive)
    // Y: Gentle/Downtempo (bottom, negative) <-> Loud/Bassy/Punchy (top, positive)
    let corr_x: f32 = pos
        .iter()
        .zip(features.iter())
        .map(|(p, f)| p[0] * (1.0 - f.organic_score - 0.5))
        .sum();
    if corr_x < 0.0 {
        for p in &mut pos {
            p[0] = -p[0];
        }
    }
    let corr_y: f32 = pos
        .iter()
        .zip(features.iter())
        .map(|(p, f)| p[1] * (f.energy + f.sub_bass + f.kick_punch - 1.2))
        .sum();
    if corr_y < 0.0 {
        for p in &mut pos {
            p[1] = -p[1];
        }
    }

    // Scale PCA initialization into [-0.85, 0.85] + deterministic tie-break jitter
    let max_abs_x = pos.iter().map(|p| p[0].abs()).fold(1e-5_f32, f32::max);
    let max_abs_y = pos.iter().map(|p| p[1].abs()).fold(1e-5_f32, f32::max);
    for (idx, p) in pos.iter_mut().enumerate() {
        let jx = ((idx % 7) as f32 - 3.0) * 1.5e-4;
        let jy = (((idx / 7) % 7) as f32 - 3.0) * 1.5e-4;
        p[0] = (p[0] / max_abs_x) * 0.85 + jx;
        p[1] = (p[1] / max_abs_y) * 0.85 + jy;
    }
    let anchors = pos.clone();

    // 4. k-NN graph (k = 8)
    let k_neighbors = 8usize.min(n - 1);
    let mut knn_edges: Vec<(usize, usize, f32)> = Vec::with_capacity(n * k_neighbors);
    if n <= 1200 {
        for i in 0..n {
            let mut dists: Vec<(usize, f32)> = (0..n)
                .filter(|&j| j != i)
                .map(|j| (j, sq_dist_slice(&std_vecs[i], &std_vecs[j])))
                .collect();
            dists.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            for &(j, sd) in dists.iter().take(k_neighbors) {
                let weight = (-sd / (2.0 * d as f32)).exp().clamp(0.05, 1.0);
                knn_edges.push((i, j, weight));
            }
        }
    } else {
        // Spatial-grid candidates on PCA + strided landmarks for fast O(N) large-library k-NN
        let grid_res = 24i32;
        let mut pca_grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, p) in anchors.iter().enumerate() {
            let gx = ((p[0] + 1.0) * 0.5 * grid_res as f32)
                .floor()
                .clamp(0.0, (grid_res - 1) as f32) as i32;
            let gy = ((p[1] + 1.0) * 0.5 * grid_res as f32)
                .floor()
                .clamp(0.0, (grid_res - 1) as f32) as i32;
            pca_grid.entry((gx, gy)).or_default().push(i);
        }

        let stride = (n / 180).max(1);
        let mut seen_stamp = vec![usize::MAX; n];
        let mut candidates = Vec::with_capacity(320);

        for i in 0..n {
            candidates.clear();
            let gx = ((anchors[i][0] + 1.0) * 0.5 * grid_res as f32)
                .floor()
                .clamp(0.0, (grid_res - 1) as f32) as i32;
            let gy = ((anchors[i][1] + 1.0) * 0.5 * grid_res as f32)
                .floor()
                .clamp(0.0, (grid_res - 1) as f32) as i32;

            for dx in -2..=2 {
                for dy in -2..=2 {
                    if let Some(bucket) = pca_grid.get(&(gx + dx, gy + dy)) {
                        for &j in bucket.iter().take(40) {
                            if j != i && seen_stamp[j] != i {
                                seen_stamp[j] = i;
                                candidates.push(j);
                            }
                        }
                    }
                }
            }
            for j in (i % stride..n).step_by(stride) {
                if j != i && seen_stamp[j] != i {
                    seen_stamp[j] = i;
                    candidates.push(j);
                }
            }

            let mut dists: Vec<(usize, f32)> = candidates
                .iter()
                .map(|&j| (j, sq_dist_slice(&std_vecs[i], &std_vecs[j])))
                .collect();
            dists.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            for &(j, sd) in dists.iter().take(k_neighbors) {
                let weight = (-sd / (2.0 * d as f32)).exp().clamp(0.05, 1.0);
                knn_edges.push((i, j, weight));
            }
        }
    }

    // 5. Iterative k-NN attraction + spatial-hash short-range repulsion
    let rep_radius = (1.15 / (n as f32).sqrt()).clamp(0.018, 0.14);
    let cell_size = rep_radius.max(0.02);
    let mut forces = vec![[0.0f32; 2]; n];
    let mut hash_grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();

    for iter in 0..40 {
        forces.fill([0.0, 0.0]);

        // Gentle anchor back to PCA geography
        for i in 0..n {
            forces[i][0] += (anchors[i][0] - pos[i][0]) * 0.06;
            forces[i][1] += (anchors[i][1] - pos[i][1]) * 0.06;
        }

        // Pull k-NN sonic neighbors closer
        for &(i, j, weight) in &knn_edges {
            let dx = pos[j][0] - pos[i][0];
            let dy = pos[j][1] - pos[i][1];
            let dist = (dx * dx + dy * dy).sqrt().max(1e-5);
            let target_gap = rep_radius * 0.55;
            if dist > target_gap {
                let pull = 0.018 * weight * ((dist - target_gap) / dist);
                forces[i][0] += dx * pull;
                forces[i][1] += dy * pull;
                forces[j][0] -= dx * pull;
                forces[j][1] -= dy * pull;
            }
        }

        // Push overlapping dots apart via spatial hash
        hash_grid.clear();
        for (i, p) in pos.iter().enumerate() {
            let cx = (p[0] / cell_size).floor() as i32;
            let cy = (p[1] / cell_size).floor() as i32;
            hash_grid.entry((cx, cy)).or_default().push(i);
        }

        for i in 0..n {
            let cx = (pos[i][0] / cell_size).floor() as i32;
            let cy = (pos[i][1] / cell_size).floor() as i32;
            for gx in (cx - 1)..=(cx + 1) {
                for gy in (cy - 1)..=(cy + 1) {
                    if let Some(bucket) = hash_grid.get(&(gx, gy)) {
                        for &j in bucket {
                            if j <= i {
                                continue;
                            }
                            let dx = pos[j][0] - pos[i][0];
                            let dy = pos[j][1] - pos[i][1];
                            let dist_sq = dx * dx + dy * dy;
                            if dist_sq < rep_radius * rep_radius {
                                let dist = dist_sq.sqrt().max(1e-5);
                                let overlap = (rep_radius - dist) / rep_radius;
                                let push = 0.28 * overlap;
                                let nx = dx / dist;
                                let ny = dy / dist;
                                forces[i][0] -= nx * push;
                                forces[i][1] -= ny * push;
                                forces[j][0] += nx * push;
                                forces[j][1] += ny * push;
                            }
                        }
                    }
                }
            }
        }

        let step_scale = 0.85 * (1.0 - (iter as f32 / 55.0));
        for i in 0..n {
            pos[i][0] = (pos[i][0] + forces[i][0] * step_scale).clamp(-1.3, 1.3);
            pos[i][1] = (pos[i][1] + forces[i][1] * step_scale).clamp(-1.3, 1.3);
        }
    }

    // 6. Center and normalize into [-0.95, 0.95]^2
    let min_x = pos.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let max_x = pos.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
    let min_y = pos.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_y = pos.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);

    let mid_x = (min_x + max_x) * 0.5;
    let mid_y = (min_y + max_y) * 0.5;
    let half_x = ((max_x - min_x) * 0.5).max(1e-4);
    let half_y = ((max_y - min_y) * 0.5).max(1e-4);

    pos.into_iter()
        .map(|p| {
            let nx = ((p[0] - mid_x) / half_x) * 0.95;
            let ny = ((p[1] - mid_y) / half_y) * 0.95;
            (
                if nx.is_finite() { nx.clamp(-0.95, 0.95) } else { 0.0 },
                if ny.is_finite() { ny.clamp(-0.95, 0.95) } else { 0.0 },
            )
        })
        .collect()
}

/// Runs multi-threaded offline Sonic DNA extraction, persists features to SQLite,
/// and computes the 2D Sonic Galaxy layout across all mapped library tracks.
pub fn run_sonic_map_build(
    db: &CatalogDb,
    hide_loops: bool,
    force_reanalyze: bool,
    use_neural_fusion: bool,
    aliases: &BTreeMap<String, String>,
    cancel: &Arc<AtomicBool>,
    mut emit: impl FnMut(EngineEvent),
) -> Result<SonicMapBuildSummary> {
    let tracks = db.list_all_tracks_for_sonic_map(hide_loops)?;
    let total_candidates = tracks.len();
    let existing_stamps = db.sonic_feature_stamps()?;

    let effnet: Option<Arc<DiscogsEffNetAnalyzer>> = if use_neural_fusion && is_model_installed() {
        let genre_engine = GenreEngine::new(aliases);
        match DiscogsEffNetAnalyzer::load_default_cached(genre_engine) {
            Ok(a) => Some(Arc::new(a)),
            Err(err) => {
                warn!("Could not load Discogs-EffNet for Sonic Map fusion: {err}");
                None
            }
        }
    } else {
        None
    };
    let effective_neural = effnet.is_some();

    let mut pending = Vec::new();
    let mut skipped_cached = 0usize;
    for t in tracks {
        if !force_reanalyze {
            if let Some(&(stored_mtime, stored_ver, stored_neural)) = existing_stamps.get(&t.id) {
                let mtime_ok = match (stored_mtime, t.file_mtime) {
                    (Some(a), Some(b)) => (a - b).abs() <= 2,
                    _ => true,
                };
                let neural_ok = !effective_neural || stored_neural;
                if stored_ver == SONIC_ANALYZER_VERSION && mtime_ok && neural_ok {
                    skipped_cached += 1;
                    continue;
                }
            }
        }
        pending.push(t);
    }

    let pending_total = pending.len();
    let mut analyzed = 0usize;
    let mut failed = 0usize;
    let mut cancelled = false;

    if pending_total > 0 {
        emit(EngineEvent::TaskUpdated(TaskProgress {
            kind: TaskKind::AnalyzingSonicMap,
            completed: 0,
            total: pending_total as u64,
            current_item: pending
                .first()
                .map(|t| t.file_name.clone())
                .unwrap_or_default(),
            detail: if effective_neural {
                "Extracting Elemental Audio DNA + Neural Style Profile".to_string()
            } else {
                "Extracting Elemental Audio DNA (offline DSP)".to_string()
            },
        }));

        let next_idx = AtomicUsize::new(0);
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).clamp(1, 6))
            .unwrap_or(2)
            .min(pending_total);

        let (tx, rx) =
            mpsc::channel::<(i64, Option<i64>, String, Result<SonicFeatures>)>();

        std::thread::scope(|scope| {
            for _ in 0..worker_count {
                let idx_ref = &next_idx;
                let pending_ref = &pending;
                let cancel_ref = cancel.clone();
                let effnet_ref = effnet.clone();
                let tx_w = tx.clone();

                scope.spawn(move || loop {
                    if cancel_ref.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = idx_ref.fetch_add(1, Ordering::Relaxed);
                    if i >= pending_ref.len() {
                        break;
                    }
                    let track = &pending_ref[i];
                    let res = extract_sonic_features_from_file(
                        Path::new(&track.file_path),
                        effnet_ref.as_deref(),
                    );
                    let _ = tx_w.send((
                        track.id,
                        track.file_mtime,
                        track.file_name.clone(),
                        res,
                    ));
                });
            }
            drop(tx);

            let mut done_count = 0usize;
            let mut last_emit = Instant::now();
            while let Ok((track_id, file_mtime, file_name, res)) = rx.recv() {
                done_count += 1;
                match res {
                    Ok(feats) => {
                        if let Err(err) = db.upsert_sonic_feature(
                            track_id,
                            file_mtime,
                            SONIC_ANALYZER_VERSION,
                            &feats,
                            0.0,
                            0.0,
                        ) {
                            warn!("Failed to store sonic features for track {track_id}: {err}");
                            failed += 1;
                        } else {
                            analyzed += 1;
                        }
                    }
                    Err(err) => {
                        warn!("Sonic extraction failed for {}: {err}", file_name);
                        failed += 1;
                    }
                }

                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                }

                if done_count == pending_total
                    || last_emit.elapsed() >= Duration::from_millis(90)
                {
                    emit(EngineEvent::TaskUpdated(TaskProgress {
                        kind: TaskKind::AnalyzingSonicMap,
                        completed: done_count as u64,
                        total: pending_total as u64,
                        current_item: file_name,
                        detail: format!(
                            "{} analyzed, {} skipped, {} failed",
                            analyzed, skipped_cached, failed
                        ),
                    }));
                    last_emit = Instant::now();
                }
            }
        });
    }

    if cancel.load(Ordering::Relaxed) {
        cancelled = true;
    }

    // Recompute 2D Sonic Galaxy layout across all currently mapped tracks
    let points = db.list_sonic_map_points(hide_loops)?;
    let layout_points = points.len();
    if layout_points > 0 {
        emit(EngineEvent::TaskUpdated(TaskProgress {
            kind: TaskKind::AnalyzingSonicMap,
            completed: pending_total as u64,
            total: pending_total.max(1) as u64,
            current_item: format!("{layout_points} mapped tracks"),
            detail: "Projecting 2D Sonic Galaxy map...".to_string(),
        }));
        let feats: Vec<SonicFeatures> = points.iter().map(|p| p.features.clone()).collect();
        let coords = compute_galaxy_layout(&feats);
        let pairs: Vec<(i64, f32, f32)> = points
            .iter()
            .zip(coords)
            .map(|(p, (x, y))| (p.track_id, x, y))
            .collect();
        db.update_sonic_map_layout(&pairs)?;
    }

    let summary = SonicMapBuildSummary {
        total_candidates,
        analyzed,
        skipped_cached,
        failed,
        cancelled,
        layout_points,
        used_neural_fusion: effective_neural,
    };

    emit(EngineEvent::TaskCleared(TaskKind::AnalyzingSonicMap));
    emit(EngineEvent::SonicMapAnalysisFinished(summary.clone()));
    emit(EngineEvent::CatalogChanged);
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camelot_parser_and_compatibility_handles_camelot_openkey_and_standard_keys() {
        assert_eq!(
            parse_camelot_key("8A"),
            Some(CamelotKey {
                number: 8,
                letter: 'A'
            })
        );
        assert_eq!(
            parse_camelot_key("08a"),
            Some(CamelotKey {
                number: 8,
                letter: 'A'
            })
        );
        assert_eq!(
            parse_camelot_key("Am"),
            Some(CamelotKey {
                number: 8,
                letter: 'A'
            })
        );
        assert_eq!(
            parse_camelot_key("A minor"),
            Some(CamelotKey {
                number: 8,
                letter: 'A'
            })
        );
        assert_eq!(
            parse_camelot_key("C"),
            Some(CamelotKey {
                number: 8,
                letter: 'B'
            })
        );
        assert_eq!(
            parse_camelot_key("F#m"),
            Some(CamelotKey {
                number: 11,
                letter: 'A'
            })
        );
        assert_eq!(
            parse_camelot_key("1m"),
            Some(CamelotKey {
                number: 8,
                letter: 'A'
            })
        );
        assert_eq!(
            parse_camelot_key("1d"),
            Some(CamelotKey {
                number: 8,
                letter: 'B'
            })
        );

        let k8a = parse_camelot_key("8A").unwrap();
        let k8b = parse_camelot_key("C maj").unwrap();
        let k9a = parse_camelot_key("Em").unwrap();
        let k7a = parse_camelot_key("Dm").unwrap();
        let k10a = parse_camelot_key("10A").unwrap();
        let k3a = parse_camelot_key("3A").unwrap();
        let k5a = parse_camelot_key("Cm").unwrap();

        assert_eq!(camelot_compatibility(k8a, k8a), KeyMatchLevel::Exact);
        assert_eq!(camelot_compatibility(k8a, k8b), KeyMatchLevel::Adjacent);
        assert_eq!(camelot_compatibility(k8a, k9a), KeyMatchLevel::Adjacent);
        assert_eq!(camelot_compatibility(k8a, k7a), KeyMatchLevel::Adjacent);
        assert_eq!(camelot_compatibility(k8a, k10a), KeyMatchLevel::EnergyBoost);
        assert_eq!(camelot_compatibility(k8a, k3a), KeyMatchLevel::EnergyBoost);
        assert_eq!(camelot_compatibility(k8a, k5a), KeyMatchLevel::Clash);
    }

    #[test]
    fn sonic_dsp_distinguishes_bassy_kick_from_airy_high_chime() {
        let sr = 44_100u32;
        let secs = 4.0f32;
        let len = (sr as f32 * secs) as usize;

        // Track A: loud 55 Hz sub-bass + periodic 128 BPM punchy 85 Hz kick transients
        let mut bass_samples = Vec::with_capacity(len);
        let beat_period = (60.0 / 128.0) * sr as f32;
        for i in 0..len {
            let t = i as f32 / sr as f32;
            let phase_in_beat = (i as f32) % beat_period;
            let kick_env = (-phase_in_beat / (sr as f32 * 0.045)).exp();
            let kick = kick_env * (2.0 * PI * 90.0 * t).sin() * 0.45;
            let sub = (2.0 * PI * 55.0 * t).sin() * 0.50;
            bass_samples.push((sub + kick).clamp(-0.98, 0.98));
        }

        // Track B: gentle airy 9 kHz shimmer + soft C major triad pad
        let mut airy_samples = Vec::with_capacity(len);
        for i in 0..len {
            let t = i as f32 / sr as f32;
            let triad = (2.0 * PI * 523.25 * t).sin() * 0.07
                + (2.0 * PI * 659.25 * t).sin() * 0.06
                + (2.0 * PI * 783.99 * t).sin() * 0.06;
            let air = (2.0 * PI * 9_200.0 * t).sin() * 0.14
                + (2.0 * PI * 11_400.0 * t).sin() * 0.10;
            airy_samples.push(triad + air);
        }

        let bass_feats = extract_sonic_features_from_samples(&bass_samples, sr);
        let airy_feats = extract_sonic_features_from_samples(&airy_samples, sr);

        assert!(
            bass_feats.sub_bass > airy_feats.sub_bass + 0.20,
            "expected bass sub_bass ({}) > airy ({})",
            bass_feats.sub_bass,
            airy_feats.sub_bass
        );
        assert!(
            bass_feats.kick_punch > airy_feats.kick_punch + 0.10,
            "expected bass kick_punch ({}) > airy ({})",
            bass_feats.kick_punch,
            airy_feats.kick_punch
        );
        assert!(
            airy_feats.air_shimmer > bass_feats.air_shimmer + 0.25,
            "expected airy air_shimmer ({}) > bass ({})",
            airy_feats.air_shimmer,
            bass_feats.air_shimmer
        );
        assert!(
            airy_feats.spectral_centroid > bass_feats.spectral_centroid + 0.30,
            "expected airy centroid ({}) > bass ({})",
            airy_feats.spectral_centroid,
            bass_feats.spectral_centroid
        );
    }

    #[test]
    fn galaxy_layout_produces_bounded_finite_clustered_coordinates() {
        let bassy = SonicFeatures {
            sub_bass: 0.92,
            bass_body: 0.85,
            kick_punch: 0.88,
            energy: 0.90,
            organic_score: 0.15,
            ..SonicFeatures::default()
        };
        let airy = SonicFeatures {
            air_shimmer: 0.90,
            spectral_centroid: 0.86,
            harmonic_brightness: 0.82,
            energy: 0.30,
            organic_score: 0.88,
            ..SonicFeatures::default()
        };
        let mid = SonicFeatures {
            low_mid: 0.65,
            high_mid: 0.60,
            presence: 0.55,
            energy: 0.58,
            organic_score: 0.45,
            ..SonicFeatures::default()
        };

        let feats = vec![
            bassy.clone(),
            bassy.clone(),
            bassy,
            airy.clone(),
            airy.clone(),
            airy,
            mid.clone(),
            mid,
        ];
        let coords = compute_galaxy_layout(&feats);
        assert_eq!(coords.len(), feats.len());
        for &(x, y) in &coords {
            assert!(x.is_finite() && y.is_finite());
            assert!((-0.96..=0.96).contains(&x), "x out of bounds: {x}");
            assert!((-0.96..=0.96).contains(&y), "y out of bounds: {y}");
        }

        // Verify bassy cluster and airy cluster stay well separated
        let avg_bassy_x = (coords[0].0 + coords[1].0 + coords[2].0) / 3.0;
        let avg_airy_x = (coords[3].0 + coords[4].0 + coords[5].0) / 3.0;
        let avg_bassy_y = (coords[0].1 + coords[1].1 + coords[2].1) / 3.0;
        let avg_airy_y = (coords[3].1 + coords[4].1 + coords[5].1) / 3.0;
        let sep = ((avg_bassy_x - avg_airy_x).powi(2) + (avg_bassy_y - avg_airy_y).powi(2)).sqrt();
        assert!(sep > 0.3, "expected bassy/airy clusters to separate, got sep={sep}");
    }
}
