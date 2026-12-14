use std::collections::HashMap;
use std::f32::consts::PI;
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, Context, Result};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
pub const FRAME_SIZE: usize = 512;
pub const HOP_SIZE: usize = 256;
pub const NUM_MEL_BANDS: usize = 96;
pub const PATCH_FRAMES: usize = 128;
pub const PATCH_HOP_FRAMES: usize = 62;

pub const FAKEPRINT_FFT_SIZE: usize = 8192;
pub const FAKEPRINT_HOP_SIZE: usize = 4096;
pub const FAKEPRINT_FREQ_MIN_BIN: usize = 512; // 1000.0 Hz at 16 kHz / 8192 FFT
pub const FAKEPRINT_FREQ_MAX_BIN: usize = 4096; // 8000.0 Hz at 16 kHz / 8192 FFT
pub const FAKEPRINT_FEATURES: usize = FAKEPRINT_FREQ_MAX_BIN - FAKEPRINT_FREQ_MIN_BIN + 1; // 3585
pub const FAKEPRINT_HULL_AREA: usize = 10;
pub const FAKEPRINT_MIN_DB: f32 = -45.0;
pub const FAKEPRINT_MAX_DB: f32 = 5.0;

#[derive(Debug, Clone)]
pub struct FakeprintExtraction {
    pub features: Vec<f32>,
    pub peak_freqs_hz: Vec<f32>,
    pub max_residue_db: f32,
}

/// Decodes an MP3 or WAV file into mono `f32` samples at its native sample rate,
/// returning `(mono_samples, native_sample_rate, total_duration_secs)`.
pub fn decode_audio_to_mono_native(
    path: &Path,
    max_duration_secs: Option<f64>,
) -> Result<(Vec<f32>, u32, f64)> {
    let file = File::open(path)
        .with_context(|| format!("Failed to open audio file {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .with_context(|| format!("Unsupported or unreadable audio format: {}", path.display()))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| anyhow!("No audio track found in {}", path.display()))?;
    let track_id = track.id;
    let src_sample_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| anyhow!("Unknown sample rate in {}", path.display()))?;
    let header_duration_secs = track
        .codec_params
        .n_frames
        .filter(|&n| n > 0)
        .map(|n| n as f64 / src_sample_rate as f64);

    let max_native_samples = max_duration_secs
        .filter(|&s| s > 0.0)
        .map(|s| (s * src_sample_rate as f64).ceil() as usize);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .with_context(|| format!("Unsupported audio codec in {}", path.display()))?;

    let mut mono_samples: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        if max_native_samples.is_some_and(|cap| mono_samples.len() >= cap) {
            break;
        }

        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let frames = decoded.frames();
        if frames == 0 {
            continue;
        }

        let buf = sample_buf.get_or_insert_with(|| {
            SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
        });
        if buf.capacity() < frames * channels {
            *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        }
        buf.copy_interleaved_ref(decoded);

        let interleaved = buf.samples();
        let inv_ch = 1.0 / channels as f32;
        for frame in interleaved.chunks_exact(channels) {
            let sum: f32 = frame.iter().copied().sum();
            mono_samples.push(sum * inv_ch);
            if max_native_samples.is_some_and(|cap| mono_samples.len() >= cap) {
                break;
            }
        }
    }

    if mono_samples.is_empty() {
        return Err(anyhow!("Decoded 0 audio samples from {}", path.display()));
    }

    let duration_secs = header_duration_secs
        .unwrap_or_else(|| mono_samples.len() as f64 / src_sample_rate as f64);
    Ok((mono_samples, src_sample_rate, duration_secs))
}

fn decode_mono_samples_loop(
    format: &mut Box<dyn symphonia::core::formats::FormatReader>,
    decoder: &mut Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    max_native_samples: Option<usize>,
) -> Vec<f32> {
    let mut mono_samples: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        if max_native_samples.is_some_and(|cap| mono_samples.len() >= cap) {
            break;
        }

        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let frames = decoded.frames();
        if frames == 0 {
            continue;
        }

        let buf = sample_buf
            .get_or_insert_with(|| SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
        if buf.capacity() < frames * channels {
            *buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        }
        buf.copy_interleaved_ref(decoded);

        let interleaved = buf.samples();
        let inv_ch = 1.0 / channels as f32;
        for frame in interleaved.chunks_exact(channels) {
            let sum: f32 = frame.iter().copied().sum();
            mono_samples.push(sum * inv_ch);
            if max_native_samples.is_some_and(|cap| mono_samples.len() >= cap) {
                break;
            }
        }
    }

    mono_samples
}

/// Decodes the representative core window (`target_window_secs`, e.g. 30s) of an audio track
/// at its native sample rate, seeking past quiet DJ intros when container seek is available.
pub fn decode_audio_core_window(
    path: &Path,
    target_window_secs: f64,
) -> Result<(Vec<f32>, u32, f64)> {
    let target_window_secs = target_window_secs.max(1.0);
    let file = File::open(path)
        .with_context(|| format!("Failed to open audio file {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .with_context(|| format!("Unsupported or unreadable audio format: {}", path.display()))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| anyhow!("No audio track found in {}", path.display()))?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let src_sample_rate = codec_params
        .sample_rate
        .ok_or_else(|| anyhow!("Unknown sample rate in {}", path.display()))?;
    let header_duration_secs = codec_params
        .n_frames
        .filter(|&n| n > 0)
        .map(|n| n as f64 / src_sample_rate as f64);

    if let Some(total_dur) = header_duration_secs.filter(|&d| d >= target_window_secs * 1.5) {
        let start_secs = (total_dur * 0.30).floor() as u64;
        if format
            .seek(
                SeekMode::Coarse,
                SeekTo::Time {
                    time: Time::new(start_secs, 0.0),
                    track_id: Some(track_id),
                },
            )
            .is_ok()
        {
            let mut decoder = symphonia::default::get_codecs()
                .make(&codec_params, &DecoderOptions::default())
                .with_context(|| format!("Unsupported audio codec in {}", path.display()))?;
            decoder.reset();
            let cap = (target_window_secs * src_sample_rate as f64).ceil() as usize;
            let samples = decode_mono_samples_loop(&mut format, &mut decoder, track_id, Some(cap));
            if !samples.is_empty() {
                return Ok((samples, src_sample_rate, total_dur));
            }
        }
    }

    // Fallback: sequential decode from start up to max(target_window_secs * 2.5, 75s) and slice middle
    let seq_cap_secs = (target_window_secs * 2.5).max(75.0);
    let (all_samples, sr, dur) = decode_audio_to_mono_native(path, Some(seq_cap_secs))?;
    let min_slice_samples = (15.0 * sr as f64) as usize;
    if all_samples.len() <= min_slice_samples {
        return Ok((all_samples, sr, dur));
    }

    let q1 = all_samples.len() / 4;
    let q3 = (all_samples.len() * 3) / 4;
    let mut mid = &all_samples[q1..q3];
    let target_len = (target_window_secs * sr as f64).round() as usize;
    if mid.len() > target_len && target_len > 0 {
        let offset = (mid.len() - target_len) / 2;
        mid = &mid[offset..offset + target_len];
    }
    Ok((mid.to_vec(), sr, dur))
}

/// Decodes two separated core-body windows (`~25%` and `~58%` into the track) in a single
/// format probe so fingerprinting inspects both tonal/harmonic body and drop/arrangement variation.
pub fn decode_audio_dual_windows(
    path: &Path,
    target_each_secs: f64,
) -> Result<(Vec<f32>, Vec<f32>, u32, f64)> {
    let target_each_secs = target_each_secs.max(1.0);
    let file = File::open(path)
        .with_context(|| format!("Failed to open audio file {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .with_context(|| format!("Unsupported or unreadable audio format: {}", path.display()))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| anyhow!("No audio track found in {}", path.display()))?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let src_sample_rate = codec_params
        .sample_rate
        .ok_or_else(|| anyhow!("Unknown sample rate in {}", path.display()))?;
    let header_duration_secs = codec_params
        .n_frames
        .filter(|&n| n > 0)
        .map(|n| n as f64 / src_sample_rate as f64);

    if let Some(total_dur) = header_duration_secs.filter(|&d| d >= target_each_secs * 3.0) {
        let s1 = (total_dur * 0.25).floor() as u64;
        let s2 = (total_dur * 0.58).floor() as u64;
        let cap = (target_each_secs * src_sample_rate as f64).ceil() as usize;
        if format
            .seek(
                SeekMode::Coarse,
                SeekTo::Time {
                    time: Time::new(s1, 0.0),
                    track_id: Some(track_id),
                },
            )
            .is_ok()
        {
            if let Ok(mut decoder) =
                symphonia::default::get_codecs().make(&codec_params, &DecoderOptions::default())
            {
                decoder.reset();
                let w1 = decode_mono_samples_loop(&mut format, &mut decoder, track_id, Some(cap));
                if !w1.is_empty()
                    && format
                        .seek(
                            SeekMode::Coarse,
                            SeekTo::Time {
                                time: Time::new(s2, 0.0),
                                track_id: Some(track_id),
                            },
                        )
                        .is_ok()
                {
                    decoder.reset();
                    let w2 = decode_mono_samples_loop(&mut format, &mut decoder, track_id, Some(cap));
                    if !w2.is_empty() {
                        return Ok((w1, w2, src_sample_rate, total_dur));
                    }
                }
            }
        }
    }

    let seq_cap_secs = (target_each_secs * 3.5).max(75.0);
    let (all_samples, sr, dur) = decode_audio_to_mono_native(path, Some(seq_cap_secs))?;
    if all_samples.len() < 2048 {
        return Err(anyhow!("Audio too short in {}", path.display()));
    }
    let q1 = all_samples.len() / 6;
    let mid = all_samples.len() / 2;
    let q3 = (all_samples.len() * 5) / 6;
    let w1 = all_samples[q1..mid].to_vec();
    let w2 = all_samples[mid..q3].to_vec();
    Ok((w1, w2, sr, dur))
}

/// Decodes an MP3 or WAV file into mono `f32` samples resampled to 16 kHz,
/// returning `(samples_16khz, duration_secs)`.
pub fn decode_audio_to_mono_16khz(path: &Path) -> Result<(Vec<f32>, f64)> {
    let (mono_samples, src_sample_rate, duration_secs) = decode_audio_to_mono_native(path, None)?;
    let resampled = resample_mono(&mono_samples, src_sample_rate, TARGET_SAMPLE_RATE);
    Ok((resampled, duration_secs))
}

/// Decodes a representative core window of an audio track resampled to 16 kHz,
/// avoiding full-file decoding on long DJ mixes while preserving the track body.
pub fn decode_audio_window_to_mono_16khz(
    path: &Path,
    target_window_secs: f64,
) -> Result<(Vec<f32>, f64)> {
    let (mono_samples, src_sample_rate, duration_secs) =
        decode_audio_core_window(path, target_window_secs)?;
    let resampled = resample_mono(&mono_samples, src_sample_rate, TARGET_SAMPLE_RATE);
    Ok((resampled, duration_secs))
}

pub fn resample_mono(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if src_rate == dst_rate || input.is_empty() {
        return input.to_vec();
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    if ratio > 1.0 {
        // Downsampling: anti-aliased windowed average over source span per output sample
        for i in 0..out_len {
            let start = (i as f64 * ratio).floor() as usize;
            let end = (((i + 1) as f64 * ratio).ceil() as usize).min(input.len());
            if start >= input.len() {
                break;
            }
            let end = end.max(start + 1).min(input.len());
            let sum: f32 = input[start..end].iter().copied().sum();
            out.push(sum / (end - start) as f32);
        }
    } else {
        // Upsampling: linear interpolation
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let idx = (pos.floor() as usize).min(input.len() - 1);
            let frac = (pos - idx as f64) as f32;
            let next = (idx + 1).min(input.len() - 1);
            out.push(input[idx] * (1.0 - frac) + input[next] * frac);
        }
    }

    out
}

struct EffNetDspCache {
    window: Vec<f32>,
    mel_fb: Vec<Vec<f32>>,
    fft: Arc<dyn Fft<f32>>,
}

static EFFNET_DSP_CACHE: OnceLock<EffNetDspCache> = OnceLock::new();

fn effnet_dsp_cache() -> &'static EffNetDspCache {
    EFFNET_DSP_CACHE.get_or_init(|| {
        let window = (0..FRAME_SIZE)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / FRAME_SIZE as f32).cos()))
            .collect();
        let mel_fb = build_slaney_mel_filterbank(
            TARGET_SAMPLE_RATE as f32,
            FRAME_SIZE,
            NUM_MEL_BANDS,
            0.0,
            8000.0,
        );
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FRAME_SIZE);
        EffNetDspCache {
            window,
            mel_fb,
            fft,
        }
    })
}

/// Computes Essentia-compatible log10 Slaney mel-spectrogram patches `[128 x 96]`
/// matching `TensorflowInputMusiCNN` / `TensorflowPredictEffnetDiscogs`.
/// For long tracks, selects up to `max_patches` evenly spaced patches from the middle 20%–80%.
pub fn extract_effnet_mel_patches(samples_16k: &[f32], max_patches: usize) -> Vec<Vec<f32>> {
    if samples_16k.is_empty() {
        return Vec::new();
    }

    let cache = effnet_dsp_cache();
    let window = &cache.window;
    let mel_fb = &cache.mel_fb;
    let fft = &cache.fft;
    let n_bins = FRAME_SIZE / 2 + 1;

    // Frame the audio into 512-sample frames with 256-sample hop
    let num_frames = if samples_16k.len() <= FRAME_SIZE {
        1
    } else {
        (samples_16k.len() - FRAME_SIZE) / HOP_SIZE + 1
    };

    let mut mel_frames: Vec<[f32; NUM_MEL_BANDS]> = Vec::with_capacity(num_frames);
    let mut fft_buf = vec![Complex::new(0.0f32, 0.0f32); FRAME_SIZE];
    let mut fft_scratch = vec![Complex::new(0.0f32, 0.0f32); fft.get_inplace_scratch_len()];
    let mut power = vec![0.0f32; n_bins];

    for f_idx in 0..num_frames {
        let start = f_idx * HOP_SIZE;
        for i in 0..FRAME_SIZE {
            let s = samples_16k.get(start + i).copied().unwrap_or(0.0);
            fft_buf[i] = Complex::new(s * window[i], 0.0);
        }
        fft.process_with_scratch(&mut fft_buf, &mut fft_scratch);

        for (b, c) in fft_buf.iter().take(n_bins).enumerate() {
            power[b] = c.re * c.re + c.im * c.im;
        }

        let mut bands = [0.0f32; NUM_MEL_BANDS];
        for (m, weights) in mel_fb.iter().enumerate() {
            let mut energy = 0.0f32;
            for (b, &w) in weights.iter().enumerate() {
                if w != 0.0 {
                    energy += w * power[b];
                }
            }
            // Essentia TensorflowInputMusiCNN compression: log10(10000 * mel + 1)
            bands[m] = (10_000.0 * energy.max(0.0) + 1.0).log10();
        }
        mel_frames.push(bands);
    }

    // Group frames into [128 x 96] patches (hop = 62 frames).
    let mut all_patches: Vec<Vec<f32>> = Vec::new();
    if mel_frames.len() < PATCH_FRAMES {
        let mut patch = Vec::with_capacity(PATCH_FRAMES * NUM_MEL_BANDS);
        for frame in &mel_frames {
            patch.extend_from_slice(frame);
        }
        patch.resize(PATCH_FRAMES * NUM_MEL_BANDS, 0.0);
        all_patches.push(patch);
    } else {
        let mut start = 0usize;
        while start + PATCH_FRAMES <= mel_frames.len() {
            let mut patch = Vec::with_capacity(PATCH_FRAMES * NUM_MEL_BANDS);
            for frame in &mel_frames[start..start + PATCH_FRAMES] {
                patch.extend_from_slice(frame);
            }
            all_patches.push(patch);
            start += PATCH_HOP_FRAMES;
        }
    }

    if max_patches == 0 || all_patches.len() <= max_patches {
        return all_patches;
    }

    // Skip DJ intro/outro tails (20%..80%) and sample `max_patches` evenly
    let total = all_patches.len();
    let lo = (total as f64 * 0.20).floor() as usize;
    let hi = ((total as f64 * 0.80).ceil() as usize).max(lo + max_patches).min(total);
    let span = hi - lo;

    let mut selected = Vec::with_capacity(max_patches);
    for i in 0..max_patches {
        let idx = if max_patches == 1 {
            lo + span / 2
        } else {
            lo + (i * (span - 1)) / (max_patches - 1)
        };
        selected.push(all_patches[idx].clone());
    }
    selected
}

fn hz_to_mel_slaney(hz: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = MIN_LOG_HZ / F_SP; // 15.0
    const LOGSTEP: f32 = 0.068_751_78; // ln(6.4) / 27.0

    if hz < MIN_LOG_HZ {
        hz / F_SP
    } else {
        MIN_LOG_MEL + (hz / MIN_LOG_HZ).ln() / LOGSTEP
    }
}

fn mel_to_hz_slaney(mel: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = MIN_LOG_HZ / F_SP;
    const LOGSTEP: f32 = 0.068_751_78;

    if mel < MIN_LOG_MEL {
        mel * F_SP
    } else {
        MIN_LOG_HZ * ((mel - MIN_LOG_MEL) * LOGSTEP).exp()
    }
}

fn build_slaney_mel_filterbank(
    sample_rate: f32,
    n_fft: usize,
    n_mels: usize,
    fmin: f32,
    fmax: f32,
) -> Vec<Vec<f32>> {
    let n_bins = n_fft / 2 + 1;
    let fft_freqs: Vec<f32> = (0..n_bins)
        .map(|k| k as f32 * (sample_rate / n_fft as f32))
        .collect();

    let min_mel = hz_to_mel_slaney(fmin);
    let max_mel = hz_to_mel_slaney(fmax);
    let mel_points: Vec<f32> = (0..=n_mels + 1)
        .map(|i| min_mel + (max_mel - min_mel) * (i as f32 / (n_mels + 1) as f32))
        .collect();
    let hz_points: Vec<f32> = mel_points.into_iter().map(mel_to_hz_slaney).collect();

    let mut bank = vec![vec![0.0f32; n_bins]; n_mels];
    for m in 0..n_mels {
        let f_left = hz_points[m];
        let f_center = hz_points[m + 1];
        let f_right = hz_points[m + 2];
        let enorm = 2.0 / (f_right - f_left).max(1e-12);

        for (k, &f) in fft_freqs.iter().enumerate() {
            if f > f_left && f < f_center {
                bank[m][k] = ((f - f_left) / (f_center - f_left).max(1e-12)) * enorm;
            } else if f >= f_center && f < f_right {
                bank[m][k] = ((f_right - f) / (f_right - f_center).max(1e-12)) * enorm;
            }
        }
    }
    bank
}

struct CachedSincKernels {
    orig_r: usize,
    new_r: usize,
    width: usize,
    filter_len: usize,
    kernels: Vec<Vec<f64>>,
    active_ranges: Vec<(usize, usize)>,
}

type SincKernelCacheMap = HashMap<(u32, u32), Arc<CachedSincKernels>>;

static SINC_KERNEL_CACHE: OnceLock<Mutex<SincKernelCacheMap>> = OnceLock::new();

fn build_sinc_kernels(orig_freq: u32, new_freq: u32) -> Arc<CachedSincKernels> {
    const LOWPASS_FILTER_WIDTH: f64 = 6.0;
    const ROLLOFF: f64 = 0.99;

    let g = gcd_u32(orig_freq, new_freq);
    let orig_r = (orig_freq / g) as usize;
    let new_r = (new_freq / g) as usize;

    let base_freq = (orig_r.min(new_r) as f64) * ROLLOFF;
    let width = ((LOWPASS_FILTER_WIDTH * orig_r as f64) / base_freq).ceil() as usize;
    let filter_len = 2 * width + orig_r;
    let scale = base_freq / orig_r as f64;

    let mut kernels = Vec::with_capacity(new_r);
    let mut active_ranges = Vec::with_capacity(new_r);

    for phase in 0..new_r {
        let phase_offset = -(phase as f64) / new_r as f64;
        let mut row = Vec::with_capacity(filter_len);
        let mut first_nz = filter_len;
        let mut end_nz = 0usize;

        for k in 0..filter_len {
            let idx = (k as isize - width as isize) as f64 / orig_r as f64;
            let t =
                ((phase_offset + idx) * base_freq).clamp(-LOWPASS_FILTER_WIDTH, LOWPASS_FILTER_WIDTH);
            let win = (t * std::f64::consts::PI / LOWPASS_FILTER_WIDTH / 2.0).cos();
            let window = win * win;
            let t_pi = t * std::f64::consts::PI;
            let sinc = if t_pi.abs() < 1e-10 {
                1.0
            } else {
                t_pi.sin() / t_pi
            };
            let val = sinc * window * scale;
            if val.abs() > 0.0 {
                if first_nz == filter_len {
                    first_nz = k;
                }
                end_nz = k + 1;
            }
            row.push(val);
        }
        if first_nz == filter_len {
            first_nz = 0;
            end_nz = 0;
        }
        kernels.push(row);
        active_ranges.push((first_nz, end_nz));
    }

    Arc::new(CachedSincKernels {
        orig_r,
        new_r,
        width,
        filter_len,
        kernels,
        active_ranges,
    })
}

fn get_sinc_kernels(orig_freq: u32, new_freq: u32) -> Arc<CachedSincKernels> {
    let map = SINC_KERNEL_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(existing) = map.lock().unwrap().get(&(orig_freq, new_freq)).cloned() {
        return existing;
    }
    let built = build_sinc_kernels(orig_freq, new_freq);
    let mut guard = map.lock().unwrap();
    guard
        .entry((orig_freq, new_freq))
        .or_insert(built)
        .clone()
}

/// Resamples audio using Hann-windowed sinc interpolation matching
/// `torchaudio.functional.resample(..., resampling_method="sinc_interp_hann", lowpass_filter_width=6, rolloff=0.99)`.
pub fn sinc_resample_hann(input: &[f32], orig_freq: u32, new_freq: u32) -> Vec<f32> {
    if input.is_empty() || orig_freq == 0 || new_freq == 0 || orig_freq == new_freq {
        return input.to_vec();
    }

    let table = get_sinc_kernels(orig_freq, new_freq);
    let orig_r = table.orig_r;
    let new_r = table.new_r;
    let width = table.width;
    let filter_len = table.filter_len;
    let kernels = &table.kernels;
    let active_ranges = &table.active_ranges;

    let input_len = input.len();
    let padded_len = input_len + width + width + orig_r;
    if padded_len < filter_len {
        return Vec::new();
    }
    let num_positions = (padded_len - filter_len) / orig_r + 1;
    let target_len = (new_r as u64 * input_len as u64).div_ceil(orig_r as u64) as usize;
    let total_cap = num_positions * new_r;
    let out_len = target_len.min(total_cap);
    let mut output = Vec::with_capacity(out_len);

    'outer: for pos in 0..num_positions {
        let start_idx = pos * orig_r;
        for phase in 0..new_r {
            if output.len() >= out_len {
                break 'outer;
            }
            let (k_start, k_end) = active_ranges[phase];
            let kernel = &kernels[phase];
            let mut sum = 0.0f64;
            for (k, &w) in kernel.iter().enumerate().take(k_end).skip(k_start) {
                let padded_idx = start_idx + k;
                if padded_idx >= width {
                    let orig_idx = padded_idx - width;
                    if orig_idx < input_len {
                        sum += input[orig_idx] as f64 * w;
                    }
                }
            }
            output.push(sum as f32);
        }
    }

    output
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

struct FakeprintDspCache {
    window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
}

static FAKEPRINT_DSP_CACHE: OnceLock<FakeprintDspCache> = OnceLock::new();

fn fakeprint_dsp_cache() -> &'static FakeprintDspCache {
    FAKEPRINT_DSP_CACHE.get_or_init(|| {
        let window = (0..FAKEPRINT_FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / FAKEPRINT_FFT_SIZE as f32).cos()))
            .collect();
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FAKEPRINT_FFT_SIZE);
        FakeprintDspCache { window, fft }
    })
}

/// Extracts ISMIR 2025 normalized spectral fakeprint features `[3585]` (1–8 kHz at 16 kHz / 8192 FFT)
/// matching `lofcz/ai-music-detector` (`n_fft=8192`, `hull_area=10`, `min_db=-45`, `max_db=5`).
pub fn extract_fakeprint_features(samples_16k: &[f32]) -> Result<FakeprintExtraction> {
    if samples_16k.len() < 2048 {
        return Err(anyhow!(
            "Audio is too short for spectral fakeprint analysis ({} samples at 16 kHz)",
            samples_16k.len()
        ));
    }

    let cache = fakeprint_dsp_cache();
    let window = &cache.window;
    let fft = &cache.fft;

    let pad = FAKEPRINT_FFT_SIZE / 2; // 4096 (PyTorch center=True, pad_mode='reflect')
    let padded_len = samples_16k.len() + 2 * pad;
    let num_frames = (padded_len - FAKEPRINT_FFT_SIZE) / FAKEPRINT_HOP_SIZE + 1;
    let num_bins = FAKEPRINT_FFT_SIZE / 2 + 1;

    let mut mean_db = vec![0.0f64; num_bins];
    let mut fft_buf = vec![Complex::new(0.0f32, 0.0f32); FAKEPRINT_FFT_SIZE];
    let mut fft_scratch = vec![Complex::new(0.0f32, 0.0f32); fft.get_inplace_scratch_len()];

    for frame in 0..num_frames {
        let start = frame * FAKEPRINT_HOP_SIZE;
        for i in 0..FAKEPRINT_FFT_SIZE {
            let s = reflect_sample(samples_16k, start + i, pad);
            fft_buf[i] = Complex::new(s * window[i], 0.0);
        }
        fft.process_with_scratch(&mut fft_buf, &mut fft_scratch);

        for (b, c) in fft_buf.iter().take(num_bins).enumerate() {
            let power = (c.re * c.re + c.im * c.im).clamp(1e-10, 1e6);
            mean_db[b] += 10.0 * (power as f64).log10();
        }
    }

    let inv_frames = 1.0 / (num_frames.max(1) as f64);
    let freq_spectrum: Vec<f32> = mean_db[FAKEPRINT_FREQ_MIN_BIN..=FAKEPRINT_FREQ_MAX_BIN]
        .iter()
        .map(|&v| (v * inv_frames) as f32)
        .collect();

    // Lower hull matching `scipy.ndimage.minimum_filter1d(size=10, mode='nearest')`
    // For even size = 10 and SciPy origin = 0, window around index i is [i - 5, i + 4].
    let n_feat = freq_spectrum.len();
    let left_off = (FAKEPRINT_HULL_AREA / 2) as isize;
    let right_off = (FAKEPRINT_HULL_AREA as isize) - 1 - left_off;
    let last_idx = (n_feat - 1) as isize;

    let mut residue = vec![0.0f32; n_feat];
    let mut raw_residue = vec![0.0f32; n_feat];
    let mut max_residue_db = 0.0f32;

    for i in 0..n_feat {
        let lo = (i as isize - left_off).clamp(0, last_idx) as usize;
        let hi = (i as isize + right_off).clamp(0, last_idx) as usize;
        let mut hull_val = f32::INFINITY;
        for &val in &freq_spectrum[lo..=hi] {
            if val < hull_val {
                hull_val = val;
            }
        }
        hull_val = hull_val.max(FAKEPRINT_MIN_DB);
        let raw_r = (freq_spectrum[i] - hull_val).max(0.0);
        raw_residue[i] = raw_r;
        let r = raw_r.min(FAKEPRINT_MAX_DB);
        residue[i] = r;
        if r > max_residue_db {
            max_residue_db = r;
        }
    }

    let denom = max_residue_db + 1e-6;
    let features: Vec<f32> = residue.iter().map(|&r| r / denom).collect();

    // Extract top 3 separated spectral peak frequencies for diagnostic explanations
    // (rank by unclamped `raw_residue` so dominant peaks do not tie at the 5 dB clamp).
    let mut peak_candidates: Vec<(f32, usize)> = Vec::new();
    for i in 1..(n_feat - 1) {
        if raw_residue[i] >= 1.5
            && raw_residue[i] >= raw_residue[i - 1]
            && raw_residue[i] > raw_residue[i + 1]
        {
            peak_candidates.push((raw_residue[i], i));
        }
    }
    peak_candidates.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut chosen_bins: Vec<usize> = Vec::new();
    for &(_, idx) in &peak_candidates {
        if chosen_bins.iter().all(|&b| b.abs_diff(idx) >= 25) {
            chosen_bins.push(idx);
            if chosen_bins.len() >= 3 {
                break;
            }
        }
    }
    let bin_hz = TARGET_SAMPLE_RATE as f32 / FAKEPRINT_FFT_SIZE as f32;
    let peak_freqs_hz = chosen_bins
        .into_iter()
        .map(|idx| (FAKEPRINT_FREQ_MIN_BIN + idx) as f32 * bin_hz)
        .collect();

    Ok(FakeprintExtraction {
        features,
        peak_freqs_hz,
        max_residue_db,
    })
}

fn reflect_sample(samples: &[f32], virt_idx: usize, pad: usize) -> f32 {
    let n = samples.len();
    if n <= 1 {
        return samples.first().copied().unwrap_or(0.0);
    }
    let max_idx = (n - 1) as isize;
    let mut idx = virt_idx as isize - pad as isize;
    // Reflect repeatedly in case audio length < pad
    loop {
        if idx < 0 {
            idx = -idx;
        } else if idx > max_idx {
            idx = 2 * max_idx - idx;
        } else {
            return samples[idx as usize];
        }
    }
}
