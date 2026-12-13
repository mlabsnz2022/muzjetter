use std::collections::BTreeSet;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::RichText;
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::source::SeekError;
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};

use crate::theme::{
    accent_cyan, render_playhead_scrubber, text_muted, text_primary, ui_icon_button, UiIcon,
};

const INITIAL_FADE_IN_MS: u32 = 10;
const POST_SEEK_DISCARD_MS: u32 = 16;
const POST_SEEK_FADE_IN_MS: u32 = 14;
const FADE_OUT_MS: u32 = 8;
const AUDIO_STALL_TIMEOUT: Duration = Duration::from_millis(650);
const RECONNECT_RETRY_INTERVAL: Duration = Duration::from_millis(500);

fn ms_to_frames(sample_rate: u32, ms: u32) -> u32 {
    ((sample_rate as u64 * ms as u64) / 1000).max(1) as u32
}

#[derive(Default)]
struct DeclickControl {
    fade_out_requested: AtomicBool,
    fade_in_requested: AtomicBool,
    frames_rendered: AtomicU64,
}

impl DeclickControl {
    fn request_fade_out(&self) {
        self.fade_in_requested.store(false, Ordering::Release);
        self.fade_out_requested.store(true, Ordering::Release);
    }

    fn request_fade_in(&self) {
        self.fade_out_requested.store(false, Ordering::Release);
        self.fade_in_requested.store(true, Ordering::Release);
    }
}

/// Micro-fade wrapper around a decoded `rodio::Source<Item = i16>` that eliminates
/// clicks/pops on play, pause, stop, and post-seek decoder transients (such as MP3 MDCT resets).
pub struct DeclickSource<S> {
    inner: S,
    control: Arc<DeclickControl>,
    channels: u16,
    sample_rate: u32,
    channel_idx: u16,
    current_frame_gain: f32,
    discard_frames: u32,
    fade_in_frames: u32,
    fade_in_total: u32,
    fade_out_frames: u32,
    fade_out_total: u32,
    muted_hold: bool,
    rendered_frames_local: u64,
}

impl<S: Source<Item = i16>> DeclickSource<S> {
    fn new(inner: S, control: Arc<DeclickControl>) -> Self {
        let channels = inner.channels().max(1);
        let sample_rate = inner.sample_rate().max(8_000);
        let fade_in_total = ms_to_frames(sample_rate, INITIAL_FADE_IN_MS);
        Self {
            inner,
            control,
            channels,
            sample_rate,
            channel_idx: 0,
            current_frame_gain: 0.0,
            discard_frames: 0,
            fade_in_frames: fade_in_total,
            fade_in_total,
            fade_out_frames: 0,
            fade_out_total: 0,
            muted_hold: false,
            rendered_frames_local: 0,
        }
    }

    fn advance_frame_gain(&mut self) -> f32 {
        if self
            .control
            .fade_in_requested
            .swap(false, Ordering::AcqRel)
        {
            self.muted_hold = false;
            self.fade_out_frames = 0;
            self.fade_in_total = ms_to_frames(self.sample_rate, INITIAL_FADE_IN_MS);
            self.fade_in_frames = self.fade_in_total;
        }

        if self.discard_frames > 0 {
            self.discard_frames -= 1;
            return 0.0;
        }

        if self.control.fade_out_requested.load(Ordering::Acquire) {
            if self.muted_hold {
                return 0.0;
            }
            if self.fade_out_frames == 0 {
                self.fade_out_total = ms_to_frames(self.sample_rate, FADE_OUT_MS);
                self.fade_out_frames = self.fade_out_total;
            }
            self.fade_out_frames -= 1;
            let gain = (self.fade_out_frames as f32 / self.fade_out_total.max(1) as f32)
                .clamp(0.0, 1.0);
            if self.fade_out_frames == 0 {
                self.muted_hold = true;
            }
            return gain;
        }

        self.fade_out_frames = 0;
        self.muted_hold = false;

        if self.fade_in_frames > 0 {
            let done = self.fade_in_total.saturating_sub(self.fade_in_frames);
            self.fade_in_frames -= 1;
            ((done + 1) as f32 / self.fade_in_total.max(1) as f32).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

impl<S: Source<Item = i16>> Iterator for DeclickSource<S> {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        let sample = self.inner.next()?;
        if self.channel_idx == 0 {
            self.rendered_frames_local = self.rendered_frames_local.saturating_add(1);
            if self.rendered_frames_local == 1 || self.rendered_frames_local.is_multiple_of(64) {
                self.control
                    .frames_rendered
                    .store(self.rendered_frames_local, Ordering::Relaxed);
            }
            self.current_frame_gain = self.advance_frame_gain();
        }
        self.channel_idx = (self.channel_idx + 1) % self.channels;
        let scaled = (sample as f32 * self.current_frame_gain)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32);
        Some(scaled as i16)
    }
}

impl<S: Source<Item = i16>> Source for DeclickSource<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.inner.try_seek(pos)?;
        self.control
            .fade_out_requested
            .store(false, Ordering::Release);
        self.control
            .fade_in_requested
            .store(false, Ordering::Release);
        self.muted_hold = false;
        self.fade_out_frames = 0;
        self.discard_frames = ms_to_frames(self.sample_rate, POST_SEEK_DISCARD_MS);
        self.fade_in_total = ms_to_frames(self.sample_rate, POST_SEEK_FADE_IN_MS);
        self.fade_in_frames = self.fade_in_total;
        self.channel_idx = 0;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackSource {
    Library,
    ReGenre,
    AiDetector,
    Playlist,
    SonicMap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackQueueItem {
    pub track_id: i64,
    pub file_path: PathBuf,
    pub duration_secs_bits: u64,
}

impl PlaybackQueueItem {
    pub fn new(track_id: i64, file_path: PathBuf, duration_secs: Option<f64>) -> Self {
        Self {
            track_id,
            file_path,
            duration_secs_bits: duration_secs.map(f64::to_bits).unwrap_or(u64::MAX),
        }
    }

    pub fn duration_secs(&self) -> Option<f64> {
        if self.duration_secs_bits == u64::MAX {
            None
        } else {
            Some(f64::from_bits(self.duration_secs_bits))
        }
    }
}

pub struct AudioPlayer {
    selected_device: Option<String>,
    volume: f32,
    stream: Option<(OutputStream, OutputStreamHandle)>,
    sink: Option<Sink>,
    declick: Option<Arc<DeclickControl>>,
    scrub_preview_secs: Option<f64>,
    current_track_id: Option<i64>,
    current_path: Option<PathBuf>,
    fallback_duration_secs: Option<f64>,
    total_duration: Duration,
    is_paused: bool,
    muted: bool,
    needle_drop_percent: u8,
    virtual_pos: Duration,
    virtual_anchor: Option<Instant>,
    device_lost: bool,
    last_render_count: u64,
    last_render_progress_at: Instant,
    next_reconnect_attempt: Instant,
    queue: Vec<PlaybackQueueItem>,
    queue_source: Option<PlaybackSource>,
    last_error: Option<String>,
}

impl AudioPlayer {
    pub fn new(device_name: Option<String>, volume: f32) -> Self {
        let now = Instant::now();
        Self {
            selected_device: device_name,
            volume: volume.clamp(0.0, 1.0),
            stream: None,
            sink: None,
            declick: None,
            scrub_preview_secs: None,
            current_track_id: None,
            current_path: None,
            fallback_duration_secs: None,
            total_duration: Duration::from_secs(1),
            is_paused: false,
            muted: false,
            needle_drop_percent: 25,
            virtual_pos: Duration::ZERO,
            virtual_anchor: None,
            device_lost: false,
            last_render_count: 0,
            last_render_progress_at: now,
            next_reconnect_attempt: now,
            queue: Vec::new(),
            queue_source: None,
            last_error: None,
        }
    }

    pub fn list_output_devices() -> Vec<String> {
        let host = rodio::cpal::default_host();
        let Ok(devices) = host.output_devices() else {
            return Vec::new();
        };
        let mut names = BTreeSet::new();
        for dev in devices {
            if let Ok(name) = dev.name() {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    names.insert(trimmed.to_string());
                }
            }
        }
        names.into_iter().collect()
    }

    pub fn set_output_device(&mut self, device_name: Option<String>) {
        if self.selected_device == device_name {
            return;
        }
        self.selected_device = device_name;

        // If a track is active, remember it & its position so we seamlessly switch devices
        let resume_info = self.current_track_id.and_then(|id| {
            self.current_path.clone().map(|p| {
                (
                    id,
                    p,
                    self.fallback_duration_secs,
                    self.position(),
                    self.is_paused,
                )
            })
        });

        self.stop();
        self.stream = None;

        if let Some((id, path, fallback_dur, pos, was_paused)) = resume_info {
            self.start_track_with_options(id, &path, fallback_dur, Some(pos), false, was_paused);
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(ref sink) = self.sink {
            sink.set_volume(if self.muted { 0.0 } else { self.volume });
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if let Some(ref sink) = self.sink {
            sink.set_volume(if self.muted { 0.0 } else { self.volume });
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn set_needle_drop_percent(&mut self, percent: u8) {
        self.needle_drop_percent = percent.clamp(5, 80);
    }

    pub fn needle_drop_percent(&self) -> u8 {
        self.needle_drop_percent
    }

    pub fn toggle_track(&mut self, track_id: i64, path: &Path, fallback_duration_secs: Option<f64>) {
        if self.current_track_id == Some(track_id) {
            self.stop();
            return;
        }
        self.start_track_with_options(track_id, path, fallback_duration_secs, None, false, false);
    }

    /// Always starts playback of `track_id`, optionally jumping to the configured needle-drop percentage for tracks > 20s.
    pub fn play_track(
        &mut self,
        track_id: i64,
        path: &Path,
        fallback_duration_secs: Option<f64>,
        needle_drop: bool,
    ) {
        self.start_track_with_options(
            track_id,
            path,
            fallback_duration_secs,
            None,
            needle_drop,
            false,
        );
    }

    fn start_track_with_options(
        &mut self,
        track_id: i64,
        path: &Path,
        fallback_duration_secs: Option<f64>,
        explicit_pos: Option<Duration>,
        needle_drop: bool,
        start_paused: bool,
    ) {
        self.stop();

        if !path.exists() {
            self.last_error = Some(format!("Audio file not found: {}", path.display()));
            return;
        }

        let file = match File::open(path) {
            Ok(f) => f,
            Err(err) => {
                self.last_error = Some(format!("Cannot open audio file: {err}"));
                return;
            }
        };

        let decoder = match Decoder::new(BufReader::new(file)) {
            Ok(d) => d,
            Err(err) => {
                self.last_error = Some(format!("Cannot decode audio file: {err}"));
                return;
            }
        };

        let total_dur = fallback_duration_secs
            .filter(|&s| s.is_finite() && s > 0.0)
            .map(Duration::from_secs_f64)
            .or_else(|| decoder.total_duration())
            .unwrap_or_else(|| Duration::from_secs(1))
            .max(Duration::from_millis(100));

        let target_pos = if let Some(p) = explicit_pos {
            p.min(total_dur)
        } else if needle_drop && total_dur > Duration::from_secs(20) {
            let frac = (self.needle_drop_percent.clamp(5, 80) as f64) / 100.0;
            Duration::from_secs_f64((total_dur.as_secs_f64() * frac.clamp(0.0, 0.99)).max(0.0))
                .min(total_dur)
        } else {
            Duration::ZERO
        };

        self.scrub_preview_secs = None;
        self.current_track_id = Some(track_id);
        self.current_path = Some(path.to_path_buf());
        self.fallback_duration_secs = fallback_duration_secs;
        self.total_duration = total_dur;
        self.is_paused = start_paused;
        self.virtual_pos = target_pos;
        self.virtual_anchor = if start_paused {
            None
        } else {
            Some(Instant::now())
        };

        if let Err(_err) = self.attach_live_decoder(decoder, target_pos, start_paused) {
            // Keep the virtual playhead moving silently (anchored after enumeration latency) so playback resumes seamlessly.
            let now = Instant::now();
            self.sink = None;
            self.declick = None;
            self.stream = None;
            self.device_lost = true;
            self.virtual_anchor = if start_paused { None } else { Some(now) };
            self.next_reconnect_attempt = now + RECONNECT_RETRY_INTERVAL;
        }
    }

    fn attach_live_path(
        &mut self,
        path: &Path,
        target_pos: Duration,
        paused: bool,
    ) -> Result<(), String> {
        self.ensure_stream()?;
        let file = File::open(path).map_err(|e| format!("Cannot open audio file: {e}"))?;
        let decoder =
            Decoder::new(BufReader::new(file)).map_err(|e| format!("Cannot decode audio file: {e}"))?;
        self.attach_live_decoder(decoder, target_pos, paused)
    }

    fn attach_live_decoder(
        &mut self,
        decoder: Decoder<BufReader<File>>,
        target_pos: Duration,
        paused: bool,
    ) -> Result<(), String> {
        self.ensure_stream()?;
        let sink = {
            let Some((_, ref handle)) = self.stream else {
                return Err("Audio stream unavailable".to_string());
            };
            match Sink::try_new(handle) {
                Ok(s) => Ok(s),
                Err(_) => {
                    self.stream = None;
                    self.ensure_stream()?;
                    let Some((_, ref new_handle)) = self.stream else {
                        return Err("Audio stream unavailable".to_string());
                    };
                    Sink::try_new(new_handle).map_err(|e| e.to_string())
                }
            }
        }?;

        let declick = Arc::new(DeclickControl::default());
        let wrapped = DeclickSource::new(decoder, Arc::clone(&declick));

        sink.set_volume(if self.muted { 0.0 } else { self.volume });
        if paused {
            sink.pause();
        }
        sink.append(wrapped);
        if target_pos > Duration::ZERO {
            let _ = sink.try_seek(target_pos.min(self.total_duration));
        }
        if !paused {
            sink.play();
        }

        let now = Instant::now();
        self.sink = Some(sink);
        self.declick = Some(declick);
        self.device_lost = false;
        self.last_render_count = 0;
        self.last_render_progress_at = now;
        self.virtual_pos = target_pos.min(self.total_duration);
        self.virtual_anchor = if paused { None } else { Some(now) };
        Ok(())
    }

    fn ensure_stream(&mut self) -> Result<(), String> {
        if self.stream.is_some() {
            return Ok(());
        }

        if let Some(ref target_name) = self.selected_device {
            let target_trimmed = target_name.trim();
            let host = rodio::cpal::default_host();
            let devices = host
                .output_devices()
                .map_err(|e| format!("Cannot enumerate audio devices: {e}"))?;
            let mut matched_dev = None;
            let mut ci_dev = None;
            for dev in devices {
                if let Ok(name) = dev.name() {
                    let trimmed = name.trim();
                    if trimmed == target_trimmed {
                        matched_dev = Some(dev);
                        break;
                    }
                    if ci_dev.is_none() && trimmed.eq_ignore_ascii_case(target_trimmed) {
                        ci_dev = Some(dev);
                    }
                }
            }
            let dev = matched_dev.or(ci_dev).ok_or_else(|| {
                format!("Audio device '{target_name}' is currently disconnected")
            })?;
            let pair = OutputStream::try_from_device(&dev)
                .map_err(|err| format!("Could not open '{target_name}': {err}"))?;
            self.stream = Some(pair);
            return Ok(());
        }

        let pair = OutputStream::try_default().map_err(|e| e.to_string())?;
        self.stream = Some(pair);
        Ok(())
    }

    pub fn toggle_pause(&mut self) {
        if self.current_track_id.is_none() {
            return;
        }
        if self.is_paused {
            self.is_paused = false;
            let now = Instant::now();
            self.virtual_anchor = Some(now);
            self.last_render_progress_at = now;
            if let Some(ref declick) = self.declick {
                self.last_render_count = declick.frames_rendered.load(Ordering::Relaxed);
                declick.request_fade_in();
            }
            if let Some(ref sink) = self.sink {
                sink.play();
            }
        } else {
            self.virtual_pos = self.position();
            self.virtual_anchor = None;
            if !self.device_lost {
                if let Some(ref sink) = self.sink {
                    if let Some(ref ctrl) = self.declick {
                        ctrl.request_fade_out();
                        std::thread::sleep(Duration::from_millis(FADE_OUT_MS as u64 + 2));
                    }
                    sink.pause();
                }
            }
            self.is_paused = true;
        }
    }

    pub fn seek(&mut self, target: Duration) {
        self.scrub_preview_secs = None;
        if self.current_track_id.is_none() {
            return;
        }
        let clamped = target.min(self.total_duration);
        self.virtual_pos = clamped;
        let now = Instant::now();
        self.virtual_anchor = if self.is_paused { None } else { Some(now) };

        if !self.device_lost {
            if let Some(ref sink) = self.sink {
                if !self.is_paused {
                    if let Some(ref ctrl) = self.declick {
                        ctrl.request_fade_out();
                        std::thread::sleep(Duration::from_millis(FADE_OUT_MS as u64 + 2));
                    }
                }
                if let Err(err) = sink.try_seek(clamped) {
                    if let Some(ref ctrl) = self.declick {
                        ctrl.fade_out_requested.store(false, Ordering::Release);
                    }
                    self.last_error = Some(format!("Seek not supported on this track: {err}"));
                } else {
                    self.last_render_progress_at = now;
                    if let Some(ref ctrl) = self.declick {
                        self.last_render_count = ctrl.frames_rendered.load(Ordering::Relaxed);
                    }
                }
            }
        }
    }

    pub fn seek_relative(&mut self, delta_secs: f64) {
        if self.current_track_id.is_none() {
            return;
        }
        let cur = self.position().as_secs_f64();
        let max_s = self.total_duration.as_secs_f64().max(0.0);
        let next = (cur + delta_secs).clamp(0.0, max_s);
        self.seek(Duration::from_secs_f64(next));
    }

    pub fn seek_fraction(&mut self, frac: f64) {
        if self.current_track_id.is_none() {
            return;
        }
        let clamped = frac.clamp(0.0, 0.99);
        let target_secs = self.total_duration.as_secs_f64() * clamped;
        self.seek(Duration::from_secs_f64(target_secs));
    }

    pub fn display_position_secs(&self) -> f64 {
        self.scrub_preview_secs
            .unwrap_or_else(|| self.position().as_secs_f64())
    }

    pub fn set_scrub_preview(&mut self, secs: f64) {
        let max_s = self.total_duration.as_secs_f64().max(0.0);
        self.scrub_preview_secs = Some(secs.clamp(0.0, max_s));
    }

    pub fn commit_scrub(&mut self, secs: f64) {
        let max_s = self.total_duration.as_secs_f64().max(0.0);
        self.seek(Duration::from_secs_f64(secs.clamp(0.0, max_s)));
    }

    fn enter_silent_recovery(&mut self) {
        let cur_pos = self.position();
        let now = Instant::now();
        self.virtual_pos = cur_pos;
        self.virtual_anchor = if self.is_paused { None } else { Some(now) };
        self.sink = None;
        self.declick = None;
        self.stream = None;
        self.device_lost = true;
        self.last_render_count = 0;
        self.next_reconnect_attempt = now + Duration::from_millis(300);
    }

    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            if !self.is_paused && !self.device_lost {
                if let Some(ref ctrl) = self.declick {
                    ctrl.request_fade_out();
                    std::thread::sleep(Duration::from_millis(FADE_OUT_MS as u64 + 2));
                }
            }
            sink.stop();
        }
        self.declick = None;
        self.scrub_preview_secs = None;
        self.current_track_id = None;
        self.current_path = None;
        self.fallback_duration_secs = None;
        self.is_paused = false;
        self.virtual_pos = Duration::ZERO;
        self.virtual_anchor = None;
        self.device_lost = false;
        self.last_render_count = 0;
    }

    pub fn shutdown(&mut self) {
        self.stop();
        self.stream = None;
    }

    pub fn set_playback_queue(&mut self, source: PlaybackSource, items: Vec<PlaybackQueueItem>) {
        if self.queue_source == Some(source) && self.queue == items {
            return;
        }
        self.queue_source = Some(source);
        self.queue = items;
    }

    pub fn queue_source(&self) -> Option<PlaybackSource> {
        self.queue_source
    }

    pub fn next_in_queue_after(&self, after_track_id: i64) -> Option<(PlaybackQueueItem, PlaybackSource)> {
        let source = self.queue_source?;
        let pos = self
            .queue
            .iter()
            .position(|it| it.track_id == after_track_id)?;
        for item in self.queue.iter().skip(pos + 1) {
            if item.file_path.exists() {
                return Some((item.clone(), source));
            }
        }
        None
    }

    /// Plays the next existing track after `after_track_id` in the active queue starting at 0:00.
    pub fn play_next_in_queue(&mut self, after_track_id: i64) -> Option<(i64, PlaybackSource)> {
        let (next_item, source) = self.next_in_queue_after(after_track_id)?;
        let dur = next_item.duration_secs();
        self.play_track(next_item.track_id, &next_item.file_path, dur, false);
        if self.current_track_id == Some(next_item.track_id) {
            Some((next_item.track_id, source))
        } else {
            None
        }
    }

    /// Polls playback completion, hardware stall detection, and same-device recovery.
    /// Returns `Some(track_id)` only when the active track finishes naturally (either live or on the virtual clock).
    pub fn poll(&mut self) -> Option<i64> {
        let active_id = self.current_track_id?;

        if let Some(ref sink) = self.sink {
            if sink.empty() {
                self.stop();
                return Some(active_id);
            }
            if !self.is_paused {
                let cur_frames = self
                    .declick
                    .as_ref()
                    .map(|d| d.frames_rendered.load(Ordering::Relaxed))
                    .unwrap_or(0);
                if cur_frames != self.last_render_count {
                    let now = Instant::now();
                    self.last_render_count = cur_frames;
                    self.last_render_progress_at = now;
                    self.virtual_pos = sink.get_pos().min(self.total_duration);
                    self.virtual_anchor = Some(now);
                } else if self.last_render_progress_at.elapsed() >= AUDIO_STALL_TIMEOUT {
                    self.enter_silent_recovery();
                }
            }
            return None;
        }

        if self.device_lost {
            if !self.is_paused && self.position() >= self.total_duration {
                self.stop();
                return Some(active_id);
            }

            let now = Instant::now();
            if now >= self.next_reconnect_attempt {
                self.next_reconnect_attempt = now + RECONNECT_RETRY_INTERVAL;
                let resume_pos = self.position();
                if let Some(path) = self.current_path.clone() {
                    let _ = self.attach_live_path(&path, resume_pos, self.is_paused);
                }
            }
        }

        None
    }

    pub fn reconnecting_device_label(&self) -> Option<String> {
        if self.device_lost && self.current_track_id.is_some() {
            Some(
                self.selected_device
                    .clone()
                    .unwrap_or_else(|| "System Default".to_string()),
            )
        } else {
            None
        }
    }

    pub fn current_track_id(&self) -> Option<i64> {
        self.current_track_id
    }

    pub fn current_path(&self) -> Option<&PathBuf> {
        self.current_path.as_ref()
    }

    pub fn is_paused(&self) -> bool {
        self.is_paused
    }

    pub fn position(&self) -> Duration {
        if !self.device_lost {
            if let Some(ref sink) = self.sink {
                return sink.get_pos().min(self.total_duration);
            }
        }
        if self.is_paused {
            self.virtual_pos.min(self.total_duration)
        } else {
            let elapsed = self
                .virtual_anchor
                .map(|t| t.elapsed())
                .unwrap_or(Duration::ZERO);
            (self.virtual_pos + elapsed).min(self.total_duration)
        }
    }

    pub fn total_duration(&self) -> Duration {
        self.total_duration
    }

    pub fn take_error(&mut self) -> Option<String> {
        self.last_error.take()
    }
}

pub fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

/// Shared inline playhead scrubber rendered for the currently playing row.
/// Dragging previews the target position visually and commits a single de-clicked
/// `try_seek` upon release, eliminating mid-drag audio stuttering.
pub fn render_inline_scrubber(
    ui: &mut egui::Ui,
    _id_salt: impl std::hash::Hash,
    slider_width: f32,
    audio: &mut AudioPlayer,
) -> bool {
    let mut interacted = false;

    ui.add_space(6.0);
    let pause_icon = if audio.is_paused() {
        UiIcon::Play
    } else {
        UiIcon::Pause
    };
    if ui_icon_button(ui, pause_icon, egui::vec2(22.0, 20.0), accent_cyan())
        .on_hover_text(if audio.is_paused() {
            "Resume"
        } else {
            "Pause"
        })
        .clicked()
    {
        audio.toggle_pause();
        interacted = true;
    }

    let total_secs = audio.total_duration().as_secs_f64().max(0.1);
    let mut pos_secs = audio.display_position_secs().clamp(0.0, total_secs);

    let (dragged, committed, clicked) = render_playhead_scrubber(
        ui,
        slider_width.max(120.0),
        20.0,
        &mut pos_secs,
        total_secs,
        None,
    );
    if dragged {
        audio.set_scrub_preview(pos_secs);
        interacted = true;
    } else if committed {
        audio.commit_scrub(pos_secs);
        interacted = true;
    } else if clicked {
        interacted = true;
    }

    ui.label(
        RichText::new(format_mm_ss(pos_secs))
            .monospace()
            .size(11.0)
            .strong()
            .color(text_primary()),
    );
    ui.label(
        RichText::new(format!("/ {}", format_mm_ss(total_secs)))
            .monospace()
            .size(11.0)
            .color(text_muted()),
    );

    if !audio.is_paused() {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }

    interacted
}

/// Detects `Shift+0` .. `Shift+9` playback percentage jump (`0%` .. `90%`) while bare
/// `1` .. `6` remain reserved for global main-tab switching.
pub fn shift_digit_seek_fraction(ui: &egui::Ui) -> Option<f64> {
    ui.input(|i| {
        if !i.modifiers.shift || i.modifiers.ctrl || i.modifiers.command || i.modifiers.alt {
            return None;
        }
        for (idx, key) in [
            egui::Key::Num0,
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
            egui::Key::Num5,
            egui::Key::Num6,
            egui::Key::Num7,
            egui::Key::Num8,
            egui::Key::Num9,
        ]
        .into_iter()
        .enumerate()
        {
            if i.key_pressed(key) {
                return Some(idx as f64 * 0.1);
            }
        }
        for ev in &i.events {
            if let egui::Event::Text(text) = ev {
                let frac = match text.as_str() {
                    ")" => Some(0.0),
                    "!" => Some(0.1),
                    "@" => Some(0.2),
                    "#" => Some(0.3),
                    "$" => Some(0.4),
                    "%" => Some(0.5),
                    "^" => Some(0.6),
                    "&" => Some(0.7),
                    "*" => Some(0.8),
                    "(" => Some(0.9),
                    _ => None,
                };
                if frac.is_some() {
                    return frac;
                }
            }
        }
        None
    })
}

/// Finds the next remaining visible track index after deleting `deleted_ids`, falling back
/// to the nearest remaining row above if deleting the bottom row(s).
pub fn next_track_index_after_delete(visible_track_ids: &[i64], deleted_ids: &[i64]) -> Option<usize> {
    if visible_track_ids.is_empty() || deleted_ids.is_empty() {
        return None;
    }
    let last_del_idx = visible_track_ids
        .iter()
        .rposition(|id| deleted_ids.contains(id))?;
    if let Some(next_idx) = (last_del_idx + 1..visible_track_ids.len())
        .find(|&idx| !deleted_ids.contains(&visible_track_ids[idx]))
    {
        return Some(next_idx);
    }
    (0..last_del_idx)
        .rev()
        .find(|&idx| !deleted_ids.contains(&visible_track_ids[idx]))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ConstantSquareSource {
        sample_rate: u32,
        channels: u16,
        amp: i16,
        cursor: usize,
        seek_calls: usize,
    }

    impl Iterator for ConstantSquareSource {
        type Item = i16;

        fn next(&mut self) -> Option<i16> {
            self.cursor += 1;
            Some(self.amp)
        }
    }

    impl Source for ConstantSquareSource {
        fn current_frame_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> u16 {
            self.channels
        }

        fn sample_rate(&self) -> u32 {
            self.sample_rate
        }

        fn total_duration(&self) -> Option<Duration> {
            Some(Duration::from_secs(60))
        }

        fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
            self.seek_calls += 1;
            Ok(())
        }
    }

    #[test]
    fn declick_source_fades_in_fades_out_and_mutes_post_seek_transient() {
        let ctrl = Arc::new(DeclickControl::default());
        let inner = ConstantSquareSource {
            sample_rate: 10_000,
            channels: 2,
            amp: 10_000,
            cursor: 0,
            seek_calls: 0,
        };
        let mut src = DeclickSource::new(inner, Arc::clone(&ctrl));

        // 1. Initial 10ms fade-in at 10 kHz = 100 stereo frames: first sample is near 0, final hits 10_000.
        let first_l = src.next().unwrap();
        let first_r = src.next().unwrap();
        assert_eq!(first_l, first_r);
        assert!(first_l < 500, "First sample should fade in smoothly, got {first_l}");

        for _ in 0..99 {
            src.next().unwrap();
            src.next().unwrap();
        }
        assert_eq!(src.next().unwrap(), 10_000);
        assert_eq!(src.next().unwrap(), 10_000);

        // 2. Request fade-out: 8ms at 10 kHz = 80 frames ramping down to 0, then held silent.
        ctrl.request_fade_out();
        let mut last = 10_000;
        for _ in 0..80 {
            let l = src.next().unwrap();
            let r = src.next().unwrap();
            assert_eq!(l, r);
            assert!(l <= last);
            last = l;
        }
        assert_eq!(last, 0);
        assert_eq!(src.next().unwrap(), 0);

        // 3. try_seek forwards to inner, resets fade-out, mutes 16ms (160 frames) discard window,
        //    then smoothly fades back in over 14ms (140 frames).
        src.try_seek(Duration::from_secs(12)).unwrap();
        assert_eq!(src.inner.seek_calls, 1);

        for _ in 0..160 {
            assert_eq!(src.next().unwrap(), 0);
            assert_eq!(src.next().unwrap(), 0);
        }

        let ramp_start = src.next().unwrap();
        let ramp_start_r = src.next().unwrap();
        assert_eq!(ramp_start, ramp_start_r);
        assert!(ramp_start > 0 && ramp_start < 500);

        for _ in 0..139 {
            src.next().unwrap();
            src.next().unwrap();
        }
        assert_eq!(src.next().unwrap(), 10_000);
    }

    #[test]
    fn audio_player_clamps_needle_drop_percent() {
        let mut player = AudioPlayer::new(None, 0.85);
        assert_eq!(player.needle_drop_percent(), 25);
        player.set_needle_drop_percent(40);
        assert_eq!(player.needle_drop_percent(), 40);
        player.set_needle_drop_percent(1);
        assert_eq!(player.needle_drop_percent(), 5);
        player.set_needle_drop_percent(99);
        assert_eq!(player.needle_drop_percent(), 80);
    }

    #[test]
    fn audio_player_queue_finds_next_existing_track_and_stops_at_end() {
        let dir = std::env::temp_dir().join(format!(
            "muzjetter_audio_queue_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f1 = dir.join("t1.mp3");
        let f2_missing = dir.join("missing.mp3");
        let f3 = dir.join("t3.mp3");
        std::fs::write(&f1, b"a").unwrap();
        std::fs::write(&f3, b"b").unwrap();

        let mut player = AudioPlayer::new(None, 0.85);
        player.set_playback_queue(
            PlaybackSource::Library,
            vec![
                PlaybackQueueItem::new(10, f1, Some(120.0)),
                PlaybackQueueItem::new(20, f2_missing, Some(130.0)),
                PlaybackQueueItem::new(30, f3, Some(140.0)),
            ],
        );

        let (next, src) = player.next_in_queue_after(10).unwrap();
        assert_eq!(next.track_id, 30);
        assert_eq!(src, PlaybackSource::Library);
        assert!(player.next_in_queue_after(30).is_none());
        assert!(player.next_in_queue_after(999).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn declick_source_tracks_rendered_frame_heartbeat() {
        let ctrl = Arc::new(DeclickControl::default());
        assert_eq!(ctrl.frames_rendered.load(Ordering::Relaxed), 0);
        let inner = ConstantSquareSource {
            sample_rate: 10_000,
            channels: 2,
            amp: 1_000,
            cursor: 0,
            seek_calls: 0,
        };
        let mut src = DeclickSource::new(inner, Arc::clone(&ctrl));
        let _ = src.next().unwrap();
        let _ = src.next().unwrap();
        assert_eq!(ctrl.frames_rendered.load(Ordering::Relaxed), 1);

        for _ in 0..63 {
            let _ = src.next().unwrap();
            let _ = src.next().unwrap();
        }
        assert_eq!(ctrl.frames_rendered.load(Ordering::Relaxed), 64);
    }

    #[test]
    fn audio_player_silent_virtual_clock_continues_seeking_pausing_and_finishing_without_device() {
        let dir = std::env::temp_dir().join(format!(
            "muzjetter_silent_clock_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("tone.wav");

        // Write a valid 4-second stereo 44.1kHz PCM WAV file
        let sample_rate: u32 = 44_100;
        let channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let data_bytes = vec![0u8; sample_rate as usize * 4 * 4];
        let byte_rate = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
        let block_align = channels * (bits_per_sample / 8);
        let riff_size = 4 + 24 + 8 + data_bytes.len() as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&byte_rate.to_le_bytes());
        wav.extend_from_slice(&block_align.to_le_bytes());
        wav.extend_from_slice(&bits_per_sample.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data_bytes.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data_bytes);
        std::fs::write(&wav_path, &wav).unwrap();

        let missing_device = "__NonExistent_USB_DAC_For_Test__".to_string();
        let mut player = AudioPlayer::new(Some(missing_device.clone()), 0.85);
        player.play_track(77, &wav_path, Some(4.0), false);

        assert_eq!(player.current_track_id(), Some(77));
        assert_eq!(
            player.reconnecting_device_label().as_deref(),
            Some(missing_device.as_str())
        );

        std::thread::sleep(Duration::from_millis(45));
        let pos1 = player.position();
        assert!(pos1 >= Duration::from_millis(25), "expected virtual clock advance, got {pos1:?}");

        // Seek works smoothly in silent mode
        player.seek_fraction(0.5);
        let pos_seek = player.position();
        assert!(
            pos_seek >= Duration::from_millis(1900) && pos_seek <= Duration::from_millis(2300),
            "expected seek near 2.0s, got {pos_seek:?}"
        );

        // Pause freezes virtual clock; resume continues it
        player.toggle_pause();
        assert!(player.is_paused());
        let paused_at = player.position();
        std::thread::sleep(Duration::from_millis(35));
        assert_eq!(player.position(), paused_at);
        player.toggle_pause();
        assert!(!player.is_paused());

        // Reaching end of track in silent mode signals natural completion so Continuous Auto-Play works
        player.seek(Duration::from_millis(3975));
        std::thread::sleep(Duration::from_millis(45));
        assert_eq!(player.poll(), Some(77));
        assert_eq!(player.current_track_id(), None);
        assert!(player.reconnecting_device_label().is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn next_track_index_after_delete_handles_middle_multi_last_and_all() {
        let visible = [10, 20, 30, 40, 50];
        assert_eq!(next_track_index_after_delete(&visible, &[20]), Some(2));
        assert_eq!(next_track_index_after_delete(&visible, &[20, 30]), Some(3));
        assert_eq!(next_track_index_after_delete(&visible, &[50]), Some(3));
        assert_eq!(next_track_index_after_delete(&visible, &[30, 50]), Some(3));
        assert_eq!(next_track_index_after_delete(&visible, &[40, 50]), Some(2));
        assert_eq!(next_track_index_after_delete(&visible, &visible), None);
        assert_eq!(next_track_index_after_delete(&[], &[10]), None);
    }
}
