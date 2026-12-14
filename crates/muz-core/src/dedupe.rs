use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{anyhow, Result};
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::audio_dsp::{decode_audio_dual_windows, resample_mono};
use crate::config::{AppConfig, DedupeMode, LibraryMode};
use crate::db::{file_mtime_epoch, normalize_db_path, CatalogDb, NewTrack, TrackRecord, TrackStatus};
use crate::genre::{destination_dir_for_genre, sanitize_windows_folder_name, GenreEngine, MUSIC_ROOT_FOLDER};
use crate::metadata::{extract_metadata, MetadataHints};
use crate::organizer::{remove_empty_genre_dir_if_safe, safe_move_file};
use crate::scanner::AudioFormat;

const FP_PREFIX: &str = "afp3:";
const FP_SAMPLE_RATE: u32 = 8_000;
const FP_BAND_EDGES_HZ: [f32; 6] = [80.0, 190.0, 440.0, 950.0, 2000.0, 3600.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DuplicateMatchKind {
    ExactByte,
    StrictSize,
    AudioFingerprint,
    MetadataDuration,
    SonicSimilarity,
}

impl DuplicateMatchKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::ExactByte => "Exact File",
            Self::StrictSize => "Strict Size",
            Self::AudioFingerprint => "Identical Audio",
            Self::MetadataDuration => "Title + Duration",
            Self::SonicSimilarity => "Sonic DNA Match",
        }
    }
}

#[derive(Debug, Clone)]
pub enum DuplicateCheckResult {
    Unique {
        blake3_hash: Option<String>,
        audio_fp: Option<String>,
    },
    Duplicate {
        matched_path: String,
        blake3_hash: Option<String>,
        audio_fp: Option<String>,
        match_kind: DuplicateMatchKind,
        reason: String,
    },
    UpgradeCandidate {
        matched_track_id: i64,
        matched_path: String,
        blake3_hash: Option<String>,
        audio_fp: Option<String>,
        reason: String,
    },
}

type BatchAudioEntry = (String, Option<f64>, String, u64, Option<String>, Option<String>, Option<String>);

/// In-memory index of files added during the current batch (essential for Dry-Run mode as well).
#[derive(Debug, Default)]
pub struct BatchIndex {
    /// size -> list of (path_string, optional_blake3_hash)
    by_size: HashMap<u64, Vec<(String, Option<String>)>>,
    /// audio_fp -> list of (path_string, duration_secs, ext, file_size)
    by_audio_fp: HashMap<String, Vec<BatchAudioEntry>>,
}

impl BatchIndex {
    pub fn record(&mut self, size: u64, path: String, hash: Option<String>) {
        self.by_size.entry(size).or_default().push((path, hash));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_audio(
        &mut self,
        size: u64,
        path: String,
        hash: Option<String>,
        audio_fp: Option<String>,
        duration_secs: Option<f64>,
        ext: String,
        artist: Option<String>,
        title: Option<String>,
        mix: Option<String>,
    ) {
        self.record(size, path.clone(), hash);
        if let Some(fp) = audio_fp {
            self.by_audio_fp
                .entry(fp)
                .or_default()
                .push((path, duration_secs, ext, size, artist, title, mix));
        }
    }

    pub fn candidates(&self, size: u64) -> Option<&[(String, Option<String>)]> {
        self.by_size.get(&size).map(Vec::as_slice)
    }
}

/// Computes BLAKE3 hex digest using a 64 KB streaming buffer.
pub fn compute_blake3(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn extract_window_features(samples_native: &[f32], native_sr: u32) -> Result<Vec<[f32; 9]>> {
    let samples = resample_mono(samples_native, native_sr, FP_SAMPLE_RATE);
    if samples.len() < 3072 {
        return Err(anyhow!("Window too short"));
    }
    let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak < 1e-5 {
        return Err(anyhow!("Window silent"));
    }

    let gate = (peak * 0.01).max(0.0008);
    let win = (FP_SAMPLE_RATE as usize / 50).max(64);
    let mut start_idx = 0usize;
    let mut i = 0usize;
    while i + win <= samples.len() {
        let rms = (samples[i..i + win].iter().map(|&x| x * x).sum::<f32>() / win as f32).sqrt();
        if rms >= gate {
            start_idx = i;
            break;
        }
        i += win / 2;
    }

    let active = &samples[start_idx..];
    let fft_len = 2048usize;
    if active.len() < fft_len {
        return Err(anyhow!("Active window too short"));
    }

    let num_frames = 17usize;
    let target_span = ((FP_SAMPLE_RATE as usize) * 9).min(active.len().saturating_sub(fft_len));
    let hop = if target_span > 0 {
        (target_span / (num_frames - 1)).max(1)
    } else {
        1
    };

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_len);
    let hann: Vec<f32> = (0..fft_len)
        .map(|k| {
            let phase = (2.0 * std::f32::consts::PI * k as f32) / (fft_len as f32 - 1.0);
            0.5 * (1.0 - phase.cos())
        })
        .collect();
    let bin_hz = FP_SAMPLE_RATE as f32 / fft_len as f32;

    let mut out = Vec::with_capacity(num_frames);
    for frame_idx in 0..num_frames {
        let offset = (frame_idx * hop).min(active.len().saturating_sub(fft_len));
        let slice = &active[offset..offset + fft_len];
        let mut buf: Vec<Complex<f32>> = slice
            .iter()
            .zip(hann.iter())
            .map(|(&s, &h)| Complex::new(s * h, 0.0))
            .collect();
        fft.process(&mut buf);

        let mut feat = [0.0f32; 9];
        // 5 spectral bands (indices 0..5)
        for b in 0..5 {
            let lo = ((FP_BAND_EDGES_HZ[b] / bin_hz).floor() as usize).max(1);
            let hi = ((FP_BAND_EDGES_HZ[b + 1] / bin_hz).ceil() as usize).min(fft_len / 2);
            let mut sum = 1e-12f32;
            for item in &buf[lo..hi] {
                sum += item.norm_sqr();
            }
            feat[b] = (sum / (hi.saturating_sub(lo).max(1)) as f32).ln();
        }
        // 4 pitch-class chroma quadrants folded across 130..1800 Hz (indices 5..9)
        let mut chroma = [1e-12f32; 4];
        let k_lo = ((130.0 / bin_hz).floor() as usize).max(1);
        let k_hi = ((1800.0 / bin_hz).ceil() as usize).min(fft_len / 2);
        for (offset, val) in buf[k_lo..k_hi].iter().enumerate() {
            let k = k_lo + offset;
            let hz = k as f32 * bin_hz;
            let semi = (12.0 * (hz / 440.0).log2()).round() as i32;
            let pc = semi.rem_euclid(12) as usize;
            chroma[pc / 3] += val.norm_sqr();
        }
        for c in 0..4 {
            feat[5 + c] = chroma[c].ln();
        }
        out.push(feat);
    }
    Ok(out)
}

/// Computes a tag-invariant 256-bit perceptual audio fingerprint (`"afp3:<64 hex>"`) combining
/// spectral and tonal chroma transitions across TWO separated track body offsets (~25% & ~58%),
/// with a strict dynamic contrast and bit-entropy guard.
pub fn compute_audio_fingerprint(path: &Path) -> Result<String> {
    let (w1, w2, native_sr, _dur) = decode_audio_dual_windows(path, 11.0)?;
    let f1 = extract_window_features(&w1, native_sr)?;
    let f2 = extract_window_features(&w2, native_sr)?;

    // 16 transitions from window 1 + 16 transitions from window 2 = 32 steps * 8 bits = 256 bits
    let mut bytes = [0u8; 32];
    let mut bit_pos = 0usize;
    let mut abs_delta_sum = 0.0f32;
    for frames in [&f1, &f2] {
        for t in 0..(frames.len() - 1) {
            let curr = &frames[t];
            let next = &frames[t + 1];
            // 4 spectral slope bits
            for b in 0..4 {
                let delta = (next[b] - next[b + 1]) - (curr[b] - curr[b + 1]);
                abs_delta_sum += delta.abs();
                if delta > 0.0 {
                    bytes[bit_pos / 8] |= 1u8 << (7 - (bit_pos % 8));
                }
                bit_pos += 1;
            }
            // 4 chroma tonal slope bits
            for c in 0..4 {
                let c_next = 5 + ((c + 1) % 4);
                let delta = (next[5 + c] - next[c_next]) - (curr[5 + c] - curr[c_next]);
                abs_delta_sum += delta.abs();
                if delta > 0.0 {
                    bytes[bit_pos / 8] |= 1u8 << (7 - (bit_pos % 8));
                }
                bit_pos += 1;
            }
        }
    }

    let mean_delta = abs_delta_sum / 256.0;
    let ones: u32 = bytes.iter().map(|b| b.count_ones()).sum();
    if mean_delta < 0.08 || !(40..=216).contains(&ones) {
        return Err(anyhow!(
            "Low-entropy audio slice (mean_delta={mean_delta:.3}, {ones}/256 active bits); skipping fingerprint for {}",
            path.display()
        ));
    }

    let mut out = String::with_capacity(FP_PREFIX.len() + 64);
    out.push_str(FP_PREFIX);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

fn parse_afp3_words(fp: &str) -> Option<[u64; 4]> {
    let hex = fp.strip_prefix(FP_PREFIX)?;
    if hex.len() != 64 {
        return None;
    }
    let mut words = [0u64; 4];
    for (idx, word) in words.iter_mut().enumerate() {
        let start = idx * 16;
        *word = u64::from_str_radix(&hex[start..start + 16], 16).ok()?;
    }
    Some(words)
}

/// Computes normalized bit-agreement in `[0.0, 1.0]` between two `afp3:` audio fingerprints.
pub fn audio_fingerprint_similarity(a: &str, b: &str) -> Option<f32> {
    let wa = parse_afp3_words(a)?;
    let wb = parse_afp3_words(b)?;
    let mut diff_bits = 0u32;
    for i in 0..4 {
        diff_bits += (wa[i] ^ wb[i]).count_ones();
    }
    Some(1.0 - (diff_bits as f32 / 256.0))
}

/// Computes a deterministic quality score and concise display label for a track format/bitrate.
pub fn audio_quality_rank(
    ext: &str,
    file_size: u64,
    duration_secs: Option<f64>,
    bitrate_kbps: Option<u32>,
    sample_rate_hz: Option<u32>,
) -> (u64, String) {
    let lower_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let is_lossless = matches!(lower_ext.as_str(), "wav" | "flac" | "aiff" | "aif" | "alac");
    let est_kbps = bitrate_kbps.filter(|&b| b > 0).or_else(|| {
        if !is_lossless {
            duration_secs
                .filter(|&d| d > 2.0)
                .map(|d| ((file_size as f64 * 8.0) / (d * 1000.0)).round() as u32)
        } else {
            None
        }
    });

    let tier: u64 = if is_lossless {
        4
    } else if let Some(kbps) = est_kbps {
        if kbps >= 280 {
            3
        } else if kbps >= 192 {
            2
        } else {
            1
        }
    } else {
        2
    };

    let sub_score: u64 = if is_lossless {
        let sr = sample_rate_hz.unwrap_or(44_100) as u64;
        (sr * 1000).saturating_add(file_size.min(999_999_999) / 1024)
    } else {
        let br = est_kbps.unwrap_or(256) as u64;
        (br * 1000).saturating_add(file_size.min(999_999_999) / 1024)
    };

    let fmt_upper = if lower_ext.is_empty() {
        "AUDIO".to_string()
    } else {
        lower_ext.to_uppercase()
    };
    let label = if is_lossless {
        if let Some(sr) = sample_rate_hz.filter(|&s| s > 44_100) {
            format!("{fmt_upper} • Lossless {:.1} kHz", sr as f32 / 1000.0)
        } else {
            format!("{fmt_upper} • Lossless")
        }
    } else if let Some(kbps) = est_kbps {
        format!("{fmt_upper} • {kbps} kbps")
    } else {
        fmt_upper
    };

    ((tier << 32) | (sub_score & 0xffff_ffff), label)
}

pub fn track_quality_rank(t: &TrackRecord) -> (u64, String) {
    audio_quality_rank(
        &t.extension,
        t.file_size,
        t.duration_secs,
        t.bitrate_kbps,
        t.sample_rate_hz,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NormalizedIdentity {
    artist: String,
    title: String,
    mix: Option<String>,
}

fn clean_norm_words(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn is_download_copy_suffix(inner_lower: &str) -> bool {
    let t = inner_lower.trim();
    t.chars().all(|c| c.is_ascii_digit())
        || t == "copy"
        || t == "dupe"
        || t.starts_with("dupe ")
}

fn is_mix_phrase(words: &str) -> bool {
    const MIX_KEYWORDS: &[&str] = &[
        "mix",
        "remix",
        "edit",
        "dub",
        "version",
        "vip",
        "rework",
        "bootleg",
        "instrumental",
        "acapella",
        "radio",
        "extended",
        "club",
        "vocal",
        "acoustic",
        "live",
        "clean",
        "dirty",
        "mashup",
        "intro",
        "outro",
        "short",
        "long",
        "reprise",
        "unplugged",
        "orig",
        "original",
    ];
    MIX_KEYWORDS
        .iter()
        .any(|kw| words.split_whitespace().any(|w| w == *kw))
}

fn extract_mix_and_core(raw_title: &str) -> (String, Option<String>) {
    let mut title = raw_title.trim().to_string();
    // Strip trailing "(1)", "(2)", "(dupe 2)", "[1]" download copy tags repeatedly
    loop {
        let trimmed = title.trim_end();
        if let Some(open) = trimmed.rfind('(') {
            if trimmed.ends_with(')') {
                let inner = &trimmed[open + 1..trimmed.len() - 1];
                if is_download_copy_suffix(&inner.to_ascii_lowercase()) {
                    title = trimmed[..open].trim().to_string();
                    continue;
                }
            }
        }
        if let Some(open) = trimmed.rfind('[') {
            if trimmed.ends_with(']') {
                let inner = &trimmed[open + 1..trimmed.len() - 1];
                if is_download_copy_suffix(&inner.to_ascii_lowercase()) {
                    title = trimmed[..open].trim().to_string();
                    continue;
                }
            }
        }
        break;
    }

    // Extract ALL parenthesized/bracketed tags anywhere in the string so trailing label tags
    // like `[Brick Frequency]` do not hide mix variants such as `(Vocal Mix)` or `(Late Hour Mix)`.
    let mut stripped = String::with_capacity(title.len());
    let mut mixes: Vec<String> = Vec::new();
    let chars: Vec<char> = title.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '(' || ch == '[' {
            let close_ch = if ch == '(' { ')' } else { ']' };
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == close_ch) {
                let end = i + 1 + rel_end;
                let inner: String = chars[i + 1..end].iter().collect();
                let words = clean_norm_words(&inner);
                if is_mix_phrase(&words) && !words.is_empty() {
                    mixes.push(words);
                    i = end + 1;
                    continue;
                }
                // Trailing standalone `[Label]` brackets at the very end are label release tags, not song title words
                let trailing_only = chars[end + 1..].iter().all(|c| c.is_whitespace());
                if ch == '[' && trailing_only && !words.is_empty() {
                    i = end + 1;
                    continue;
                }
            }
        }
        stripped.push(ch);
        i += 1;
    }

    // Also handle dash-separated mix suffixes without parentheses, e.g. `My Boots - Vocal Mix`
    let mut core_raw = stripped.trim().to_string();
    if let Some((left, right)) = core_raw.rsplit_once(" - ") {
        let right_words = clean_norm_words(right);
        if is_mix_phrase(&right_words) && !left.trim().is_empty() {
            mixes.push(right_words);
            core_raw = left.trim().to_string();
        }
    }

    let mix = if mixes.is_empty() {
        None
    } else {
        Some(mixes.join(" "))
    };
    (clean_norm_words(&core_raw), mix)
}

fn is_generic_artist(artist_norm: &str) -> bool {
    artist_norm.is_empty()
        || matches!(
            artist_norm,
            "unknown"
                | "unknown artist"
                | "various"
                | "various artists"
                | "va"
                | "artist"
                | "none"
                | "untitled"
        )
}

fn extract_mix_for_track(t: &TrackRecord) -> Option<String> {
    if let Some(ref title) = t.title {
        let (_, m) = extract_mix_and_core(title);
        if m.is_some() {
            return m;
        }
    }
    let stem = Path::new(&t.file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&t.file_name);
    let (_, m) = extract_mix_and_core(stem);
    m
}

pub fn extract_mix_from_name_or_title(title: Option<&str>, file_path_or_name: &Path) -> Option<String> {
    if let Some(ti) = title {
        let (_, m) = extract_mix_and_core(ti);
        if m.is_some() {
            return m;
        }
    }
    let stem = file_path_or_name
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let (_, m) = extract_mix_and_core(stem);
    m
}

fn strip_leading_track_num(stem: &str) -> &str {
    let s = stem.trim();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() && i < 3 {
        i += 1;
    }
    if i > 0 && i < bytes.len() {
        let rest = s[i..].trim_start();
        if let Some(after_sep) = rest
            .strip_prefix('-')
            .or_else(|| rest.strip_prefix('.'))
            .or_else(|| rest.strip_prefix(' '))
        {
            return after_sep.trim_start();
        }
    }
    s
}

fn normalize_track_identity(t: &TrackRecord) -> Option<NormalizedIdentity> {
    parse_normalized_identity(t.artist.as_deref(), t.title.as_deref(), &t.file_name)
}

fn parse_normalized_identity(
    artist_tag: Option<&str>,
    title_tag: Option<&str>,
    file_name: &str,
) -> Option<NormalizedIdentity> {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    let clean_stem = strip_leading_track_num(stem);

    let (raw_artist, raw_title) = match (
        artist_tag.map(str::trim).filter(|s| !s.is_empty()),
        title_tag.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(a), Some(title)) => (a.to_string(), title.to_string()),
        _ => {
            if let Some((a, b)) = clean_stem
                .split_once(" - ")
                .or_else(|| clean_stem.split_once(" – "))
                .or_else(|| clean_stem.split_once(" — "))
            {
                (a.trim().to_string(), b.trim().to_string())
            } else if let Some(title) = title_tag.map(str::trim).filter(|s| !s.is_empty()) {
                (String::new(), title.to_string())
            } else {
                (String::new(), clean_stem.to_string())
            }
        }
    };

    let (title_core, mix_from_title) = extract_mix_and_core(&raw_title);
    let mix = mix_from_title.or_else(|| {
        let (_, m) = extract_mix_and_core(clean_stem);
        m
    });
    let artist_core = clean_norm_words(&raw_artist);
    if title_core.len() < 3 {
        return None;
    }
    Some(NormalizedIdentity {
        artist: artist_core,
        title: title_core,
        mix,
    })
}

fn is_generic_title(title_norm: &str) -> bool {
    let t = title_norm.trim();
    t.len() < 3
        || matches!(
            t,
            "intro" | "outro" | "interlude" | "skit" | "untitled" | "track" | "audio" | "demo" | "master" | "mixdown"
        )
        || t.starts_with("track ")
        || t.chars().all(|c| c.is_ascii_digit() || c == ' ')
}

fn token_jaccard(a: &str, b: &str) -> f32 {
    let ta: std::collections::HashSet<&str> = a.split_whitespace().collect();
    let tb: std::collections::HashSet<&str> = b.split_whitespace().collect();
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.intersection(&tb).count() as f32;
    let union = ta.union(&tb).count() as f32;
    if union == 0.0 { 0.0 } else { inter / union }
}

fn artists_compatible(a: &str, b: &str) -> bool {
    if is_generic_artist(a) || is_generic_artist(b) {
        return false;
    }
    if a == b {
        return true;
    }
    let stop: std::collections::HashSet<&str> = [
        "feat", "ft", "featuring", "and", "the", "with", "vs", "br", "dj", "artist",
    ]
    .into_iter()
    .collect();
    let ta: std::collections::HashSet<&str> = a
        .split_whitespace()
        .filter(|w| w.len() >= 2 && !stop.contains(*w))
        .collect();
    let tb: std::collections::HashSet<&str> = b
        .split_whitespace()
        .filter(|w| w.len() >= 2 && !stop.contains(*w))
        .collect();
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let inter = ta.intersection(&tb).count();
    let union = ta.union(&tb).count();
    let min_len = ta.len().min(tb.len());
    inter == min_len || (inter >= 2 && inter * 3 >= union * 2)
}

fn titles_similar(a: &str, b: &str) -> bool {
    if is_generic_title(a) || is_generic_title(b) {
        return false;
    }
    if a == b || (a.len() >= 4 && b.len() >= 4 && (a.contains(b) || b.contains(a))) {
        return true;
    }
    token_jaccard(a, b) >= 0.50
}

fn names_plausibly_same_song(
    a: Option<&NormalizedIdentity>,
    b: Option<&NormalizedIdentity>,
    require_name_match: bool,
) -> bool {
    if !require_name_match {
        return true;
    }
    let (Some(ia), Some(ib)) = (a, b) else {
        return true;
    };
    let a_rich = !is_generic_artist(&ia.artist) && !is_generic_title(&ia.title);
    let b_rich = !is_generic_artist(&ib.artist) && !is_generic_title(&ib.title);
    if !a_rich || !b_rich {
        // One side is an unnamed rip like "Track 01.mp3": if its title isn't generic, require title match;
        // otherwise allow acoustic matching.
        if !is_generic_title(&ia.title) && !is_generic_title(&ib.title) {
            return titles_similar(&ia.title, &ib.title);
        }
        return true;
    }
    if !titles_similar(&ia.title, &ib.title) {
        return false;
    }
    artists_compatible(&ia.artist, &ib.artist)
}

fn mix_variants_compatible(a: &Option<String>, b: &Option<String>, protect_mix_variants: bool) -> bool {
    if !protect_mix_variants {
        return true;
    }
    match (a.as_deref(), b.as_deref()) {
        (None, None) => true,
        (Some(x), Some(y)) => x == y,
        (Some("original mix"), None) | (None, Some("original mix")) => true,
        (Some("original"), None) | (None, Some("original")) => true,
        _ => false,
    }
}

/// Checks whether a candidate file duplicates an already-sorted track in SQLite or the current batch
/// (legacy signature defaulting to mix-variant + name protection ON and no quality-upgrade override).
pub fn check_duplicate(
    candidate_path: &Path,
    file_size: u64,
    precomputed_hash: Option<String>,
    mode: DedupeMode,
    db: &CatalogDb,
    batch_index: &BatchIndex,
) -> Result<DuplicateCheckResult> {
    check_duplicate_with_options(
        candidate_path,
        file_size,
        precomputed_hash,
        None,
        None,
        None,
        None,
        None,
        None,
        mode,
        true,
        true,
        false,
        db,
        batch_index,
    )
}

/// Multi-tier duplicate check for incoming files and ZIP entries:
/// - Tier 1: `StrictSizeOnly` or exact `Size + BLAKE3`.
/// - Tier 2 (`ExactAndAudioFingerprint`): tag-invariant core-body PCM fingerprint matching against
///   DB & batch (`afp3:`), respecting `protect_mix_variants`, `require_name_match`, & duration bounds,
///   and detecting quality upgrades when `prefer_higher_quality` is enabled.
#[allow(clippy::too_many_arguments)]
pub fn check_duplicate_with_options(
    candidate_path: &Path,
    file_size: u64,
    precomputed_hash: Option<String>,
    candidate_ext: Option<&str>,
    candidate_artist: Option<&str>,
    candidate_title: Option<&str>,
    candidate_duration_secs: Option<f64>,
    candidate_bitrate_kbps: Option<u32>,
    candidate_sample_rate_hz: Option<u32>,
    mode: DedupeMode,
    protect_mix_variants: bool,
    require_name_match: bool,
    prefer_higher_quality: bool,
    db: &CatalogDb,
    batch_index: &BatchIndex,
) -> Result<DuplicateCheckResult> {
    let db_matches = db.find_tracks_by_size(file_size)?;
    let batch_matches = batch_index.candidates(file_size);

    let has_any_size_match =
        !db_matches.is_empty() || batch_matches.is_some_and(|v| !v.is_empty());

    if has_any_size_match && mode == DedupeMode::StrictSizeOnly {
        let matched_path = db_matches
            .first()
            .map(|t| t.file_path.clone())
            .or_else(|| {
                batch_matches
                    .and_then(|v| v.first())
                    .map(|(p, _)| p.clone())
            })
            .unwrap_or_default();
        return Ok(DuplicateCheckResult::Duplicate {
            matched_path,
            blake3_hash: precomputed_hash,
            audio_fp: None,
            match_kind: DuplicateMatchKind::StrictSize,
            reason: "Strict Size Match".to_string(),
        });
    }

    let mut cand_hash = precomputed_hash;
    if has_any_size_match {
        let resolved_hash = match cand_hash.take() {
            Some(h) => h,
            None => compute_blake3(candidate_path)?,
        };

        for existing in &db_matches {
            if !Path::new(&existing.file_path).exists() {
                continue;
            }
            let existing_hash = match &existing.blake3_hash {
                Some(h) => h.clone(),
                None => {
                    if let Ok(h) = compute_blake3(Path::new(&existing.file_path)) {
                        let _ = db.update_track_hash(existing.id, &h);
                        h
                    } else {
                        continue;
                    }
                }
            };
            if existing_hash == resolved_hash {
                return Ok(DuplicateCheckResult::Duplicate {
                    matched_path: existing.file_path.clone(),
                    blake3_hash: Some(resolved_hash),
                    audio_fp: existing.audio_fp.clone(),
                    match_kind: DuplicateMatchKind::ExactByte,
                    reason: "Exact File (Size + BLAKE3)".to_string(),
                });
            }
        }

        if let Some(batch_items) = batch_matches {
            for (existing_path, existing_hash_opt) in batch_items {
                let existing_hash = match existing_hash_opt {
                    Some(h) => h.clone(),
                    None => {
                        let p = Path::new(existing_path);
                        if p.exists() {
                            match compute_blake3(p) {
                                Ok(h) => h,
                                Err(_) => continue,
                            }
                        } else {
                            continue;
                        }
                    }
                };
                if existing_hash == resolved_hash {
                    return Ok(DuplicateCheckResult::Duplicate {
                        matched_path: existing_path.clone(),
                        blake3_hash: Some(resolved_hash),
                        audio_fp: None,
                        match_kind: DuplicateMatchKind::ExactByte,
                        reason: "Exact File (Same Batch)".to_string(),
                    });
                }
            }
        }
        cand_hash = Some(resolved_hash);
    }

    if mode != DedupeMode::ExactAndAudioFingerprint {
        return Ok(DuplicateCheckResult::Unique {
            blake3_hash: cand_hash,
            audio_fp: None,
        });
    }

    let cand_fp = compute_audio_fingerprint(candidate_path).ok();
    let Some(ref fp) = cand_fp else {
        return Ok(DuplicateCheckResult::Unique {
            blake3_hash: cand_hash,
            audio_fp: None,
        });
    };

    let ext = candidate_ext
        .map(ToString::to_string)
        .or_else(|| {
            candidate_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
        })
        .unwrap_or_default();
    let (cand_score, cand_qual_lbl) = audio_quality_rank(
        &ext,
        file_size,
        candidate_duration_secs,
        candidate_bitrate_kbps,
        candidate_sample_rate_hz,
    );

    let cand_file_name = candidate_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let cand_identity = parse_normalized_identity(candidate_artist, candidate_title, cand_file_name);
    let cand_mix = extract_mix_from_name_or_title(candidate_title, candidate_path);
    let mut matched: Option<(TrackRecord, f32)> = None;
    for existing in db.find_tracks_by_audio_fp(fp)? {
        if let (Some(d1), Some(d2)) = (candidate_duration_secs, existing.duration_secs) {
            if (d1 - d2).abs() > 3.5 {
                continue;
            }
        }
        let ex_mix = extract_mix_for_track(&existing);
        if !mix_variants_compatible(&cand_mix, &ex_mix, protect_mix_variants) {
            continue;
        }
        let ex_identity = normalize_track_identity(&existing);
        if !names_plausibly_same_song(cand_identity.as_ref(), ex_identity.as_ref(), require_name_match) {
            continue;
        }
        if Path::new(&existing.file_path).exists() {
            matched = Some((existing, 1.0));
            break;
        }
    }

    if matched.is_none() {
        for existing in db.list_tracks_with_audio_fp()? {
            if let (Some(d1), Some(d2)) = (candidate_duration_secs, existing.duration_secs) {
                if (d1 - d2).abs() > 3.5 {
                    continue;
                }
            }
            let ex_mix = extract_mix_for_track(&existing);
            if !mix_variants_compatible(&cand_mix, &ex_mix, protect_mix_variants) {
                continue;
            }
            let ex_identity = normalize_track_identity(&existing);
            if !names_plausibly_same_song(cand_identity.as_ref(), ex_identity.as_ref(), require_name_match) {
                continue;
            }
            if let Some(ref efp) = existing.audio_fp {
                if let Some(sim) = audio_fingerprint_similarity(fp, efp) {
                    if sim >= 0.91 && Path::new(&existing.file_path).exists() {
                        matched = Some((existing, sim));
                        break;
                    }
                }
            }
        }
    }

    if let Some((existing, sim)) = matched {
        let (exist_score, exist_qual_lbl) = track_quality_rank(&existing);
        let pct = (sim * 100.0).round() as i32;
        if prefer_higher_quality && (cand_score >> 32) > (exist_score >> 32) {
            return Ok(DuplicateCheckResult::UpgradeCandidate {
                matched_track_id: existing.id,
                matched_path: existing.file_path,
                blake3_hash: cand_hash,
                audio_fp: cand_fp,
                reason: format!(
                    "Quality Upgrade ({cand_qual_lbl} > {exist_qual_lbl}, {pct}% audio match)"
                ),
            });
        }
        let reason = if sim >= 0.999 {
            if existing.extension.eq_ignore_ascii_case(&ext) {
                "Identical Audio (Re-tagged copy)".to_string()
            } else {
                format!(
                    "Identical Audio ({} vs {})",
                    ext.to_uppercase(),
                    existing.extension.to_uppercase()
                )
            }
        } else {
            format!("Cross-Format Audio Match ({pct}% similarity)")
        };
        return Ok(DuplicateCheckResult::Duplicate {
            matched_path: existing.file_path,
            blake3_hash: cand_hash,
            audio_fp: cand_fp,
            match_kind: DuplicateMatchKind::AudioFingerprint,
            reason,
        });
    }

    for (existing_fp, entries) in &batch_index.by_audio_fp {
        let sim = if existing_fp == fp {
            Some(1.0)
        } else {
            audio_fingerprint_similarity(fp, existing_fp).filter(|&s| s >= 0.91)
        };
        if let Some(sim) = sim {
            for (existing_path, existing_dur, existing_ext, _sz, existing_art, existing_title, existing_mix) in entries {
                if let (Some(d1), Some(d2)) = (candidate_duration_secs, *existing_dur) {
                    if (d1 - d2).abs() > 3.5 {
                        continue;
                    }
                }
                if !mix_variants_compatible(&cand_mix, existing_mix, protect_mix_variants) {
                    continue;
                }
                let ex_fname = Path::new(existing_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let ex_identity = parse_normalized_identity(existing_art.as_deref(), existing_title.as_deref(), ex_fname);
                if !names_plausibly_same_song(cand_identity.as_ref(), ex_identity.as_ref(), require_name_match) {
                    continue;
                }
                let reason = if existing_ext.eq_ignore_ascii_case(&ext) {
                    "Identical Audio (Same Batch)".to_string()
                } else {
                    format!(
                        "Cross-Format Audio Match (Same Batch, {}%)",
                        (sim * 100.0).round() as i32
                    )
                };
                return Ok(DuplicateCheckResult::Duplicate {
                    matched_path: existing_path.clone(),
                    blake3_hash: cand_hash,
                    audio_fp: cand_fp,
                    match_kind: DuplicateMatchKind::AudioFingerprint,
                    reason,
                });
            }
        }
    }

    Ok(DuplicateCheckResult::Unique {
        blake3_hash: cand_hash,
        audio_fp: cand_fp,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateMember {
    pub track: TrackRecord,
    pub playlist_names: Vec<String>,
    pub quality_score: u64,
    pub quality_label: String,
    pub is_quarantined: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub group_id: String,
    pub match_kind: DuplicateMatchKind,
    pub reason: String,
    pub similarity_pct: Option<f32>,
    pub has_quality_upgrade: bool,
    pub is_quarantined_dupe: bool,
    pub recommended_keep_id: i64,
    pub members: Vec<DuplicateMember>,
}

impl DuplicateGroup {
    pub fn is_verified(&self) -> bool {
        self.has_quality_upgrade
            || self.is_quarantined_dupe
            || matches!(
                self.match_kind,
                DuplicateMatchKind::ExactByte
                    | DuplicateMatchKind::StrictSize
                    | DuplicateMatchKind::AudioFingerprint
            )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DuplicateScanReport {
    pub scanned_tracks: usize,
    pub computed_audio_fps: usize,
    pub groups: Vec<DuplicateGroup>,
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

/// Scans the catalog across Organizer or DJ Tag-Only modes to surface quarantined `DUPES\` pairs,
/// exact byte/hash copies, re-tagged/cross-format audio matches, metadata+duration pairs, and high-similarity Sonic DNA matches.
pub fn scan_library_duplicates<F>(
    db: &CatalogDb,
    config: &AppConfig,
    compute_missing_fps: bool,
    mut on_progress: F,
) -> Result<DuplicateScanReport>
where
    F: FnMut(u64, u64, &str) + Send,
{
    let mut tracks = db.list_all_tracks_for_dedupe(config.hide_loops_in_library)?;
    let ignored = db.list_ignored_duplicate_pairs().unwrap_or_default();
    let playlist_map = db.list_track_playlist_names().unwrap_or_default();

    // Optionally backfill audio_fp multi-threaded for tracks missing it
    let mut computed_audio_fps = 0usize;
    if compute_missing_fps {
        let missing_indices: Vec<(usize, String, String)> = tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                !t.audio_fp
                    .as_deref()
                    .is_some_and(|fp| fp.starts_with(FP_PREFIX))
                    && Path::new(&t.file_path).is_file()
            })
            .map(|(i, t)| (i, t.file_path.clone(), t.file_name.clone()))
            .collect();
        let total = missing_indices.len() as u64;
        if total > 0 {
            on_progress(0, total, "Fingerprinting library tracks...");
            let next_work = AtomicUsize::new(0);
            let done_ctr = AtomicUsize::new(0);
            let results_mutex = std::sync::Mutex::new(Vec::with_capacity(missing_indices.len()));
            let progress_mutex = std::sync::Mutex::new(&mut on_progress);
            let worker_count = std::thread::available_parallelism()
                .map(|n| n.get().clamp(1, 6))
                .unwrap_or(4)
                .min(missing_indices.len());

            std::thread::scope(|scope| {
                for _ in 0..worker_count {
                    scope.spawn(|| loop {
                        let work_idx = next_work.fetch_add(1, Ordering::Relaxed);
                        if work_idx >= missing_indices.len() {
                            break;
                        }
                        let (track_idx, ref path_str, ref file_name) = missing_indices[work_idx];
                        let fp_opt = compute_audio_fingerprint(Path::new(path_str)).ok();
                        let completed = done_ctr.fetch_add(1, Ordering::Relaxed) + 1;
                        results_mutex.lock().unwrap().push((track_idx, fp_opt));
                        if completed.is_multiple_of(4) || completed as u64 == total {
                            if let Ok(mut cb) = progress_mutex.lock() {
                                cb(completed as u64, total, file_name);
                            }
                        }
                    });
                }
            });

            let fp_results = results_mutex.into_inner().unwrap_or_default();
            for (idx, fp_opt) in fp_results {
                if let Some(fp) = fp_opt {
                    let tid = tracks[idx].id;
                    let _ = db.update_track_audio_fp(tid, &fp);
                    tracks[idx].audio_fp = Some(fp);
                    computed_audio_fps += 1;
                }
            }
            on_progress(total, total, "Matching duplicate clusters...");
        }
    }

    let n = tracks.len();
    if n < 2 {
        return Ok(DuplicateScanReport {
            scanned_tracks: n,
            computed_audio_fps,
            groups: Vec::new(),
        });
    }

    let mut id_to_idx: HashMap<i64, usize> = HashMap::with_capacity(n);
    let mut path_to_idx: HashMap<String, usize> = HashMap::with_capacity(n);
    for (idx, t) in tracks.iter().enumerate() {
        id_to_idx.insert(t.id, idx);
        path_to_idx.insert(normalize_db_path(Path::new(&t.file_path)), idx);
    }

    let is_ignored_pair = |a_id: i64, b_id: i64| -> bool {
        let key = if a_id < b_id { (a_id, b_id) } else { (b_id, a_id) };
        ignored.contains(&key)
    };

    let mut uf = UnionFind::new(n);
    let mut comp_members: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    let mut edge_info: HashMap<(usize, usize), (DuplicateMatchKind, String, Option<f32>)> =
        HashMap::new();
    let mixes: Vec<Option<String>> = tracks.iter().map(extract_mix_for_track).collect();
    let identities: Vec<Option<NormalizedIdentity>> = tracks.iter().map(normalize_track_identity).collect();
    let mut link_edge = |uf: &mut UnionFind,
                         i: usize,
                         j: usize,
                         kind: DuplicateMatchKind,
                         reason: String,
                         sim: Option<f32>,
                         strict_clique: bool| {
        if i == j {
            return;
        }
        let ra = uf.find(i);
        let rb = uf.find(j);
        if ra == rb {
            return;
        }
        // Check EVERY cross-pair so ignored pairs, mix variants, or different track names never snowball
        for &mi in &comp_members[ra] {
            for &mj in &comp_members[rb] {
                if is_ignored_pair(tracks[mi].id, tracks[mj].id) {
                    return;
                }
                if strict_clique {
                    if !mix_variants_compatible(
                        &mixes[mi],
                        &mixes[mj],
                        config.dedupe_protect_mix_variants,
                    ) {
                        return;
                    }
                    if !names_plausibly_same_song(
                        identities[mi].as_ref(),
                        identities[mj].as_ref(),
                        config.dedupe_require_name_match,
                    ) {
                        return;
                    }
                    if let (Some(d1), Some(d2)) = (tracks[mi].duration_secs, tracks[mj].duration_secs)
                    {
                        if (d1 - d2).abs() > 3.5 {
                            return;
                        }
                    }
                }
            }
        }
        uf.union(ra, rb);
        let new_root = uf.find(ra);
        let old_root = if new_root == ra { rb } else { ra };
        let moved = std::mem::take(&mut comp_members[old_root]);
        comp_members[new_root].extend(moved);
        let key = if i < j { (i, j) } else { (j, i) };
        edge_info.entry(key).or_insert((kind, reason, sim));
    };

    // 1. Pair quarantined DUPES with their recorded original (or hash/fp fallback)
    for (i, t) in tracks.iter().enumerate() {
        if t.status != TrackStatus::Dupe {
            continue;
        }
        if let Some(ref orig_path) = t.duplicate_of_path {
            let norm = normalize_db_path(Path::new(orig_path));
            if let Some(&orig_idx) = path_to_idx.get(&norm) {
                let reason = t
                    .dupe_reason
                    .clone()
                    .unwrap_or_else(|| "Quarantined on import".to_string());
                let kind = if reason.contains("Audio") || reason.contains("Format") {
                    DuplicateMatchKind::AudioFingerprint
                } else {
                    DuplicateMatchKind::ExactByte
                };
                link_edge(&mut uf, i, orig_idx, kind, reason, None, false);
            }
        }
    }

    // 2. Exact Size / BLAKE3 across all tracks
    let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        by_size.entry(t.file_size).or_default().push(i);
    }
    for (_sz, idxs) in by_size {
        if idxs.len() < 2 {
            continue;
        }
        if config.dedupe_mode == DedupeMode::StrictSizeOnly {
            let anchor = idxs[0];
            for &other in &idxs[1..] {
                link_edge(
                    &mut uf,
                    anchor,
                    other,
                    DuplicateMatchKind::StrictSize,
                    "Identical Byte Size".to_string(),
                    Some(100.0),
                    false,
                );
            }
            continue;
        }
        let mut by_hash: HashMap<String, Vec<usize>> = HashMap::new();
        for &idx in &idxs {
            let h = match &tracks[idx].blake3_hash {
                Some(existing) => existing.clone(),
                None => {
                    let p = Path::new(&tracks[idx].file_path);
                    if p.is_file() {
                        if let Ok(computed) = compute_blake3(p) {
                            let _ = db.update_track_hash(tracks[idx].id, &computed);
                            computed
                        } else {
                            continue;
                        }
                    } else {
                        continue;
                    }
                }
            };
            by_hash.entry(h).or_default().push(idx);
        }
        for (_h, hidxs) in by_hash {
            if hidxs.len() >= 2 {
                let anchor = hidxs[0];
                for &other in &hidxs[1..] {
                    link_edge(
                        &mut uf,
                        anchor,
                        other,
                        DuplicateMatchKind::ExactByte,
                        "Exact File (Size + BLAKE3)".to_string(),
                        Some(100.0),
                        false,
                    );
                }
            }
        }
    }

    // 3. Audio Fingerprint exact & cross-format similarity (afp2 only)
    let mut by_fp: HashMap<String, Vec<usize>> = HashMap::new();
    let mut fp_indices: Vec<usize> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        if let Some(ref fp) = t.audio_fp {
            if fp.starts_with(FP_PREFIX) {
                by_fp.entry(fp.clone()).or_default().push(i);
                fp_indices.push(i);
            }
        }
    }
    for fidxs in by_fp.values() {
        if fidxs.len() >= 2 {
            for a_pos in 0..fidxs.len() {
                let anchor = fidxs[a_pos];
                for &other in &fidxs[a_pos + 1..] {
                    if let (Some(d1), Some(d2)) =
                        (tracks[anchor].duration_secs, tracks[other].duration_secs)
                    {
                        if (d1 - d2).abs() > 4.0 {
                            continue;
                        }
                    }
                    let cross_ext =
                        !tracks[anchor].extension.eq_ignore_ascii_case(&tracks[other].extension);
                    let reason = if cross_ext {
                        format!(
                            "Identical Audio ({} vs {})",
                            tracks[anchor].extension.to_uppercase(),
                            tracks[other].extension.to_uppercase()
                        )
                    } else {
                        "Identical Audio (Re-tagged copy)".to_string()
                    };
                    link_edge(
                        &mut uf,
                        anchor,
                        other,
                        DuplicateMatchKind::AudioFingerprint,
                        reason,
                        Some(100.0),
                        true,
                    );
                }
            }
        }
    }
    // Cross-format bit similarity across fingerprints with close durations
    if fp_indices.len() >= 2 {
        fp_indices.sort_by(|&a, &b| {
            tracks[a]
                .duration_secs
                .unwrap_or(0.0)
                .total_cmp(&tracks[b].duration_secs.unwrap_or(0.0))
        });
        for pos_a in 0..fp_indices.len() {
            let ia = fp_indices[pos_a];
            let dur_a = tracks[ia].duration_secs;
            let fp_a = tracks[ia].audio_fp.as_deref().unwrap_or_default();
            for &ib in &fp_indices[pos_a + 1..] {
                let dur_b = tracks[ib].duration_secs;
                if let (Some(da), Some(db_v)) = (dur_a, dur_b) {
                    if db_v - da > 3.5 {
                        break;
                    }
                }
                if uf.find(ia) == uf.find(ib) {
                    continue;
                }
                if let Some(fp_b) = tracks[ib].audio_fp.as_deref() {
                    if let Some(sim) = audio_fingerprint_similarity(fp_a, fp_b) {
                        if sim >= 0.91 {
                            let pct = (sim * 100.0).round();
                            link_edge(
                                &mut uf,
                                ia,
                                ib,
                                DuplicateMatchKind::AudioFingerprint,
                                format!("Cross-Format Audio Match ({:.0}%)", pct),
                                Some(pct),
                                true,
                            );
                        }
                    }
                }
            }
        }
    }

    // 4. Normalized Metadata (Artist + Title + Mix Guard + Duration) -> "Review Possible"
    // Groups by normalized core title first so featured/collaborator variations (e.g. "Artist" vs
    // "Artist, Guest") still meet when artists_compatible holds, while strictly blocking different
    // artists and generic/short placeholder titles.
    let mut by_title: HashMap<String, Vec<(usize, NormalizedIdentity)>> = HashMap::new();
    for (i, id_opt) in identities.iter().enumerate() {
        if let Some(id) = id_opt {
            if is_generic_artist(&id.artist) || is_generic_title(&id.title) {
                continue;
            }
            by_title
                .entry(id.title.clone())
                .or_default()
                .push((i, id.clone()));
        }
    }
    for (_key, bucket) in by_title {
        if bucket.len() < 2 {
            continue;
        }
        for a_pos in 0..bucket.len() {
            let (ia, ref ida) = bucket[a_pos];
            for (ib, ref idb) in &bucket[a_pos + 1..] {
                let ib = *ib;
                if uf.find(ia) == uf.find(ib) {
                    continue;
                }
                if !artists_compatible(&ida.artist, &idb.artist) {
                    continue;
                }
                if !mix_variants_compatible(&ida.mix, &idb.mix, config.dedupe_protect_mix_variants) {
                    continue;
                }
                if let (Some(da), Some(db_v)) = (tracks[ia].duration_secs, tracks[ib].duration_secs) {
                    let tol = (da.max(db_v) * 0.015).max(2.5);
                    if (da - db_v).abs() > tol {
                        continue;
                    }
                }
                if let (Some(fpa), Some(fpb)) =
                    (tracks[ia].audio_fp.as_deref(), tracks[ib].audio_fp.as_deref())
                {
                    if let Some(sim) = audio_fingerprint_similarity(fpa, fpb) {
                        if sim < 0.72 {
                            continue;
                        }
                    }
                }
                link_edge(
                    &mut uf,
                    ia,
                    ib,
                    DuplicateMatchKind::MetadataDuration,
                    "Same Artist, Title & Duration".to_string(),
                    None,
                    true,
                );
            }
        }
    }

    // Group connected components and build UI-ready DuplicateGroups
    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let root = uf.find(i);
        comps.entry(root).or_default().push(i);
    }

    let kind_priority = |k: DuplicateMatchKind| -> u8 {
        match k {
            DuplicateMatchKind::ExactByte => 5,
            DuplicateMatchKind::StrictSize => 4,
            DuplicateMatchKind::AudioFingerprint => 3,
            DuplicateMatchKind::MetadataDuration => 2,
            DuplicateMatchKind::SonicSimilarity => 1,
        }
    };

    let mut groups: Vec<DuplicateGroup> = Vec::new();
    for (_root, member_indices) in comps {
        if member_indices.len() < 2 {
            continue;
        }
        // Choose best summary match_kind & reason across edges connecting this component
        let mut best_kind = DuplicateMatchKind::MetadataDuration;
        let mut best_reason = String::from("Duplicate Match");
        let mut best_sim: Option<f32> = None;
        let mut best_prio = 0u8;
        for a_pos in 0..member_indices.len() {
            for b_pos in (a_pos + 1)..member_indices.len() {
                let i = member_indices[a_pos];
                let j = member_indices[b_pos];
                let key = if i < j { (i, j) } else { (j, i) };
                if let Some((k, r, s)) = edge_info.get(&key) {
                    let p = kind_priority(*k);
                    if p > best_prio {
                        best_prio = p;
                        best_kind = *k;
                        best_reason = r.clone();
                        best_sim = *s;
                    }
                }
            }
        }

        let mut members: Vec<DuplicateMember> = member_indices
            .into_iter()
            .map(|idx| {
                let t = tracks[idx].clone();
                let (q_score, q_lbl) = track_quality_rank(&t);
                let playlists = playlist_map.get(&t.id).cloned().unwrap_or_default();
                let is_quarantined = t.status == TrackStatus::Dupe;
                DuplicateMember {
                    track: t,
                    playlist_names: playlists,
                    quality_score: q_score,
                    quality_label: q_lbl,
                    is_quarantined,
                }
            })
            .collect();

        // Sort: highest quality tier/score first, then non-quarantined, then playlists, then lowest id
        members.sort_by(|a, b| {
            (b.quality_score >> 32)
                .cmp(&(a.quality_score >> 32))
                .then_with(|| a.is_quarantined.cmp(&b.is_quarantined))
                .then_with(|| (!b.playlist_names.is_empty()).cmp(&(!a.playlist_names.is_empty())))
                .then_with(|| b.quality_score.cmp(&a.quality_score))
                .then_with(|| a.track.id.cmp(&b.track.id))
        });

        let recommended_keep_id = members[0].track.id;
        let best_tier = members[0].quality_score >> 32;
        let has_quarantined = members.iter().any(|m| m.is_quarantined);
        let has_quality_upgrade = members.iter().any(|m| (m.quality_score >> 32) < best_tier)
            && (has_quarantined
                && members[0].is_quarantined
                || !has_quarantined && members.iter().any(|m| (m.quality_score >> 32) != best_tier));

        groups.push(DuplicateGroup {
            group_id: format!("dup-{}", recommended_keep_id),
            match_kind: best_kind,
            reason: best_reason,
            similarity_pct: best_sim,
            has_quality_upgrade,
            is_quarantined_dupe: has_quarantined,
            recommended_keep_id,
            members,
        });
    }

    // Order groups: Quality Upgrades first, then Exact, AudioFingerprint, Metadata, Sonic
    groups.sort_by(|a, b| {
        b.has_quality_upgrade
            .cmp(&a.has_quality_upgrade)
            .then_with(|| kind_priority(b.match_kind).cmp(&kind_priority(a.match_kind)))
            .then_with(|| a.recommended_keep_id.cmp(&b.recommended_keep_id))
    });

    Ok(DuplicateScanReport {
        scanned_tracks: n,
        computed_audio_fps,
        groups,
    })
}

/// Promotes `keep_track_id` as the primary library copy in place of `replace_track_id`,
/// transferring playlist memberships and either trashing or quarantining `replace_track_id`.
pub fn swap_duplicate_track(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    mode: LibraryMode,
    keep_track_id: i64,
    replace_track_id: i64,
    trash_replaced: bool,
    permanent_delete: bool,
) -> Result<()> {
    let keep = db
        .get_track_by_id(keep_track_id)?
        .ok_or_else(|| anyhow!("Track #{keep_track_id} not found"))?;
    let replace = db
        .get_track_by_id(replace_track_id)?
        .ok_or_else(|| anyhow!("Track #{replace_track_id} not found"))?;

    let keep_src = PathBuf::from(&keep.file_path);
    if !keep_src.exists() {
        return Err(anyhow!("Kept track file does not exist: {}", keep_src.display()));
    }
    let replace_src = PathBuf::from(&replace.file_path);

    let _ = db.transfer_playlist_memberships(replace.id, keep.id);

    if mode == LibraryMode::InPlaceTagger {
        if replace_src.exists() {
            if permanent_delete {
                fs::remove_file(&replace_src)?;
            } else {
                trash::delete(&replace_src)?;
            }
        }
        db.delete_track_by_id(replace.id)?;
        let _ = db.log_activity(
            "info",
            "duplicate_resolve",
            &format!("Kept {} and removed duplicate {}", keep.file_name, replace.file_name),
            Some(&replace_src),
            Some(&keep_src),
            None,
        );
        return Ok(());
    }

    let out_dir = output_dir.ok_or_else(|| anyhow!("Output folder is not configured"))?;
    let target_genre = if keep.status == TrackStatus::Dupe || keep.status == TrackStatus::Unknown {
        if replace.status == TrackStatus::Sorted && !replace.genre.trim().is_empty() {
            replace.genre.clone()
        } else if keep.status == TrackStatus::Dupe {
            "UNKNOWN".to_string()
        } else {
            keep.genre.clone()
        }
    } else {
        keep.genre.clone()
    };

    // 1. Dispose / quarantine replaced file first so filenames don't collide
    let old_replace_parent = replace_src.parent().map(Path::to_path_buf);
    if trash_replaced {
        if replace_src.exists() {
            if permanent_delete {
                fs::remove_file(&replace_src)?;
            } else {
                trash::delete(&replace_src)?;
            }
        }
        db.delete_track_by_id(replace.id)?;
    } else {
        let dupes_dir = destination_dir_for_genre(out_dir, "DUPES");
        fs::create_dir_all(&dupes_dir)?;
        let dupe_dest = if replace_src.exists() {
            let cand = unique_destination_path(&dupes_dir, &replace.file_name, true);
            safe_move_file(&replace_src, &cand, replace.file_size, replace.blake3_hash.as_deref())?;
            cand
        } else {
            dupes_dir.join(&replace.file_name)
        };
        db.demote_track_to_dupe(
            replace.id,
            &dupe_dest,
            &keep.file_path,
            "Replaced by preferred copy",
        )?;
    }
    if let Some(ref vacated) = old_replace_parent {
        let _ = remove_empty_genre_dir_if_safe(vacated, out_dir);
    }

    // 2. Move kept file into target library folder if it was quarantined in DUPES or UNKNOWN
    let clean_target = sanitize_windows_folder_name(&target_genre);
    let target_status = if clean_target.eq_ignore_ascii_case("UNKNOWN") || clean_target.is_empty() {
        TrackStatus::Unknown
    } else {
        TrackStatus::Sorted
    };
    let final_genre = if target_status == TrackStatus::Unknown {
        "UNKNOWN".to_string()
    } else {
        clean_target
    };
    let target_dir = destination_dir_for_genre(out_dir, &final_genre);
    fs::create_dir_all(&target_dir)?;

    let norm_target_dir = normalize_db_path(&target_dir);
    let final_path = if keep_src
        .parent()
        .is_some_and(|p| normalize_db_path(p) == norm_target_dir)
    {
        keep_src.clone()
    } else {
        let cand = unique_destination_path(&target_dir, &keep.file_name, false);
        safe_move_file(&keep_src, &cand, keep.file_size, keep.blake3_hash.as_deref())?;
        if let Some(old_keep_parent) = keep_src.parent() {
            let _ = remove_empty_genre_dir_if_safe(old_keep_parent, out_dir);
        }
        cand
    };

    let gsource = if keep.status == TrackStatus::Dupe {
        replace.genre_source.clone()
    } else {
        keep.genre_source.clone()
    };
    db.promote_dupe_track_record(keep.id, &final_path, &final_genre, target_status, &gsource)?;
    if !trash_replaced {
        // Keep duplicate_of_path accurate after final move
        let _ = db.demote_track_to_dupe(
            replace.id,
            &PathBuf::from(
                db.get_track_by_id(replace.id)?
                    .map(|r| r.file_path)
                    .unwrap_or_default(),
            ),
            &final_path.to_string_lossy(),
            "Replaced by preferred copy",
        );
    }

    let _ = db.log_activity(
        "info",
        "duplicate_swap",
        &format!(
            "Promoted {} -> {}\\ ({} {})",
            keep.file_name,
            final_genre,
            if trash_replaced { "trashed" } else { "moved to DUPES:" },
            replace.file_name
        ),
        Some(&keep_src),
        Some(&final_path),
        None,
    );
    Ok(())
}

/// Moves an active library track into `<output_dir>\DUPES\` linked against `original_track_id`.
pub fn move_track_to_dupes(
    db: &CatalogDb,
    output_dir: &Path,
    dupe_track_id: i64,
    original_track_id: i64,
    reason: &str,
) -> Result<PathBuf> {
    let dupe = db
        .get_track_by_id(dupe_track_id)?
        .ok_or_else(|| anyhow!("Track #{dupe_track_id} not found"))?;
    let orig = db
        .get_track_by_id(original_track_id)?
        .ok_or_else(|| anyhow!("Original track #{original_track_id} not found"))?;
    let src = PathBuf::from(&dupe.file_path);
    if !src.exists() {
        return Err(anyhow!("File does not exist on disk: {}", src.display()));
    }
    let _ = db.transfer_playlist_memberships(dupe.id, orig.id);
    let dupes_dir = destination_dir_for_genre(output_dir, "DUPES");
    fs::create_dir_all(&dupes_dir)?;
    let dest = unique_destination_path(&dupes_dir, &dupe.file_name, true);
    safe_move_file(&src, &dest, dupe.file_size, dupe.blake3_hash.as_deref())?;
    if let Some(old_parent) = src.parent() {
        let _ = remove_empty_genre_dir_if_safe(old_parent, output_dir);
    }
    db.demote_track_to_dupe(dupe.id, &dest, &orig.file_path, reason)?;
    let _ = db.log_activity(
        "info",
        "move_to_dupes",
        &format!("Moved duplicate {} -> DUPES\\", dupe.file_name),
        Some(&src),
        Some(&dest),
        None,
    );
    Ok(dest)
}

/// Scans `output_dir` for any pre-existing `.mp3`/`.wav` files not yet in SQLite so
/// duplicate detection and genre counts reflect existing files in the destination folder.
pub fn sync_existing_output_library(
    output_dir: &Path,
    genre_engine: &GenreEngine,
    db: &CatalogDb,
) -> Result<usize> {
    if !output_dir.exists() {
        return Ok(0);
    }

    let _ = db.remove_missing_tracks_under(output_dir);

    let mut added = 0usize;
    let walker = WalkDir::new(output_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if name == ".muzjetter_tmp" {
                return false;
            }
            // Skip top-level SAMPLEPACKS, APPS, SETS, and ERRORED buckets so sample loops / app demos / exported sets / quarantined archives aren't re-indexed as music tracks
            if e.depth() == 1
                && (name.eq_ignore_ascii_case("SAMPLEPACKS")
                    || name.eq_ignore_ascii_case("APPS")
                    || name.eq_ignore_ascii_case("SETS")
                    || name.eq_ignore_ascii_case("ERRORED"))
            {
                return false;
            }
            true
        });

    for entry_res in walker {
        let Ok(entry) = entry_res else {
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(fmt) = AudioFormat::from_path(path) else {
            continue;
        };
        if db.track_exists_by_path(path).unwrap_or(false) {
            continue;
        }

        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let mtime = file_mtime_epoch(path);
        let rel = path.strip_prefix(output_dir).unwrap_or(path);
        let mut comps = rel.components();
        let top_folder = comps
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .unwrap_or("UNKNOWN");
        let second_folder = comps.next().and_then(|c| c.as_os_str().to_str());

        let (status, genre_name) = if top_folder.eq_ignore_ascii_case(MUSIC_ROOT_FOLDER) {
            match second_folder {
                Some(sub) => (TrackStatus::Sorted, sanitize_windows_folder_name(sub)),
                None => (TrackStatus::Unknown, "UNKNOWN".to_string()),
            }
        } else if top_folder.eq_ignore_ascii_case("DUPES") {
            (TrackStatus::Dupe, "DUPES".to_string())
        } else if top_folder.eq_ignore_ascii_case("UNKNOWN") {
            (TrackStatus::Unknown, "UNKNOWN".to_string())
        } else if top_folder.eq_ignore_ascii_case("LOOPS") {
            (TrackStatus::Sorted, "LOOPS".to_string())
        } else if top_folder.eq_ignore_ascii_case("AI_GENERATED") {
            (TrackStatus::Sorted, "AI_GENERATED".to_string())
        } else {
            (TrackStatus::Sorted, sanitize_windows_folder_name(top_folder))
        };

        let meta = extract_metadata(path, genre_engine, MetadataHints::default());
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();

        let new_track = NewTrack {
            file_path: path.to_string_lossy().to_string(),
            original_path: path.to_string_lossy().to_string(),
            source_zip: None,
            file_name,
            extension: fmt.ext_str().to_string(),
            file_size: size,
            blake3_hash: None, // Computed lazily on size collision or duplicate scan
            genre: genre_name,
            genre_source: meta
                .genre_source
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| "Folder".to_string()),
            raw_tag_genre: meta.raw_genre,
            artist: meta.artist,
            title: meta.title,
            album: meta.album,
            bpm: meta.bpm,
            duration_secs: meta.duration_secs,
            comment: meta.comment,
            musical_key: meta.musical_key,
            file_mtime: mtime,
            bitrate_kbps: meta.bitrate_kbps,
            sample_rate_hz: meta.sample_rate_hz,
            audio_fp: None,
            status,
            duplicate_of_path: None,
            dupe_reason: None,
            batch_id: "existing_sync".to_string(),
        };

        db.insert_track(&new_track)?;
        added += 1;
    }

    Ok(added)
}

fn is_skipped_dj_system_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case(".muzjetter_tmp")
        || name.eq_ignore_ascii_case("_Serato_")
        || name.eq_ignore_ascii_case("_Serato_Backup")
        || name.eq_ignore_ascii_case("PIONEER")
        || name.eq_ignore_ascii_case("Engine Library")
        || name.eq_ignore_ascii_case(".git")
        || name.eq_ignore_ascii_case("$RECYCLE.BIN")
        || name.eq_ignore_ascii_case("System Volume Information")
}

/// Scans an existing DJ / music library (`library_dir`) read-only without moving or renaming any files.
/// Uses embedded audio tags verbatim (`UNKNOWN` / Untagged when no genre tag exists) and refreshes
/// SQLite rows whenever a file's size or mtime changes externally.
pub fn sync_in_place_library<F>(
    library_dir: &Path,
    genre_engine: &GenreEngine,
    db: &CatalogDb,
    mut on_progress: F,
) -> Result<usize>
where
    F: FnMut(u64, u64, &str),
{
    if !library_dir.exists() {
        return Ok(0);
    }

    let _ = db.remove_missing_tracks_under(library_dir);
    let existing_stamps = db.list_indexed_track_stamps()?;

    let walker = WalkDir::new(library_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                if is_skipped_dj_system_dir(&name) {
                    return false;
                }
            }
            true
        });

    let mut audio_files: Vec<(PathBuf, AudioFormat)> = Vec::new();
    for entry_res in walker {
        let Ok(entry) = entry_res else {
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if let Some(fmt) = AudioFormat::from_path(path) {
            audio_files.push((path.to_path_buf(), fmt));
        }
    }

    let total = audio_files.len() as u64;
    let mut updated_count = 0usize;

    for (idx, (path, fmt)) in audio_files.into_iter().enumerate() {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();

        if idx == 0 || idx % 25 == 0 || idx + 1 == total as usize {
            on_progress((idx + 1) as u64, total, &file_name);
        }

        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mtime = file_mtime_epoch(&path);
        let norm_key = normalize_db_path(&path);

        if let Some(&(_id, prev_size, prev_mtime)) = existing_stamps.get(&norm_key) {
            let mtime_unchanged = match (prev_mtime, mtime) {
                (Some(a), Some(b)) => (a - b).abs() <= 2,
                (None, None) => true,
                _ => false,
            };
            if prev_size == size && mtime_unchanged {
                continue;
            }
        }

        let meta = extract_metadata(&path, genre_engine, MetadataHints::default());
        let raw_clean = meta
            .raw_genre
            .as_deref()
            .map(str::trim)
            .filter(|s| {
                !s.is_empty()
                    && !matches!(
                        s.to_ascii_lowercase().as_str(),
                        "unknown" | "none" | "untagged" | "n/a"
                    )
            })
            .map(ToString::to_string);

        let (status, genre_name, genre_source) = match raw_clean {
            Some(exact_tag) => {
                let src = meta
                    .genre_source
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_else(|| "ID3 Tag".to_string());
                (TrackStatus::Sorted, exact_tag, src)
            }
            None => (
                TrackStatus::Unknown,
                "UNKNOWN".to_string(),
                "Untagged".to_string(),
            ),
        };

        let track = NewTrack {
            file_path: path.to_string_lossy().to_string(),
            original_path: path.to_string_lossy().to_string(),
            source_zip: None,
            file_name,
            extension: fmt.ext_str().to_string(),
            file_size: size,
            blake3_hash: None,
            genre: genre_name,
            genre_source,
            raw_tag_genre: meta.raw_genre,
            artist: meta.artist,
            title: meta.title,
            album: meta.album,
            bpm: meta.bpm,
            duration_secs: meta.duration_secs,
            comment: meta.comment,
            musical_key: meta.musical_key,
            file_mtime: mtime,
            bitrate_kbps: meta.bitrate_kbps,
            sample_rate_hz: meta.sample_rate_hz,
            audio_fp: None,
            status,
            duplicate_of_path: None,
            dupe_reason: None,
            batch_id: "in_place_sync".to_string(),
        };

        db.insert_track(&track)?;
        updated_count += 1;
    }

    Ok(updated_count)
}

/// Computes a collision-free destination path inside `target_dir`.
pub fn unique_destination_path(target_dir: &Path, desired_filename: &str, is_dupe: bool) -> PathBuf {
    let candidate = target_dir.join(desired_filename);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(desired_filename);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("track");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");

    let mut counter = 2usize;
    loop {
        let name = if is_dupe {
            if ext.is_empty() {
                format!("{stem} (dupe {counter})")
            } else {
                format!("{stem} (dupe {counter}).{ext}")
            }
        } else if ext.is_empty() {
            format!("{stem} ({counter})")
        } else {
            format!("{stem} ({counter}).{ext}")
        };
        let next = target_dir.join(name);
        if !next.exists() {
            return next;
        }
        counter += 1;
    }
}
