use std::f32::consts::PI;
use std::fs::File;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
pub const FRAME_SIZE: usize = 512;
pub const HOP_SIZE: usize = 256;
pub const NUM_MEL_BANDS: usize = 96;
pub const PATCH_FRAMES: usize = 128;
pub const PATCH_HOP_FRAMES: usize = 62;

/// Decodes an MP3 or WAV file into mono `f32` samples resampled to 16 kHz,
/// returning `(samples_16khz, duration_secs)`.
pub fn decode_audio_to_mono_16khz(path: &Path) -> Result<(Vec<f32>, f64)> {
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

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .with_context(|| format!("Unsupported audio codec in {}", path.display()))?;

    let mut mono_samples: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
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
        }
    }

    if mono_samples.is_empty() {
        return Err(anyhow!("Decoded 0 audio samples from {}", path.display()));
    }

    let duration_secs = mono_samples.len() as f64 / src_sample_rate as f64;
    let resampled = resample_mono(&mono_samples, src_sample_rate, TARGET_SAMPLE_RATE);
    Ok((resampled, duration_secs))
}

fn resample_mono(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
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

/// Computes Essentia-compatible log10 Slaney mel-spectrogram patches `[128 x 96]`
/// matching `TensorflowInputMusiCNN` / `TensorflowPredictEffnetDiscogs`.
/// For long tracks, selects up to `max_patches` evenly spaced patches from the middle 20%–80%.
pub fn extract_effnet_mel_patches(samples_16k: &[f32], max_patches: usize) -> Vec<Vec<f32>> {
    if samples_16k.is_empty() {
        return Vec::new();
    }

    // Periodic Hann window (size 512)
    let window: Vec<f32> = (0..FRAME_SIZE)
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
    let n_bins = FRAME_SIZE / 2 + 1;

    // Frame the audio into 512-sample frames with 256-sample hop
    let num_frames = if samples_16k.len() <= FRAME_SIZE {
        1
    } else {
        (samples_16k.len() - FRAME_SIZE) / HOP_SIZE + 1
    };

    let mut mel_frames: Vec<[f32; NUM_MEL_BANDS]> = Vec::with_capacity(num_frames);
    let mut fft_buf = vec![Complex::new(0.0f32, 0.0f32); FRAME_SIZE];
    let mut power = vec![0.0f32; n_bins];

    for f_idx in 0..num_frames {
        let start = f_idx * HOP_SIZE;
        for i in 0..FRAME_SIZE {
            let s = samples_16k.get(start + i).copied().unwrap_or(0.0);
            fft_buf[i] = Complex::new(s * window[i], 0.0);
        }
        fft.process(&mut fft_buf);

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
