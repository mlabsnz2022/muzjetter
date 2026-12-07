use std::collections::BTreeSet;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use egui::RichText;
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::source::SeekError;
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};

use crate::theme::accent_cyan;

const INITIAL_FADE_IN_MS: u32 = 10;
const POST_SEEK_DISCARD_MS: u32 = 16;
const POST_SEEK_FADE_IN_MS: u32 = 14;
const FADE_OUT_MS: u32 = 8;

fn ms_to_frames(sample_rate: u32, ms: u32) -> u32 {
    ((sample_rate as u64 * ms as u64) / 1000).max(1) as u32
}

#[derive(Default)]
struct DeclickControl {
    fade_out_requested: AtomicBool,
    fade_in_requested: AtomicBool,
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
    queue: Vec<PlaybackQueueItem>,
    queue_source: Option<PlaybackSource>,
    last_error: Option<String>,
}

impl AudioPlayer {
    pub fn new(device_name: Option<String>, volume: f32) -> Self {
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
            self.start_track(id, &path, fallback_dur);
            if pos > Duration::ZERO {
                self.seek(pos);
            }
            if was_paused {
                if let Some(ref sink) = self.sink {
                    sink.pause();
                }
                self.is_paused = true;
            }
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
        self.start_track(track_id, path, fallback_duration_secs);
    }

    /// Always starts playback of `track_id`, optionally jumping to the configured needle-drop percentage for tracks > 20s.
    pub fn play_track(
        &mut self,
        track_id: i64,
        path: &Path,
        fallback_duration_secs: Option<f64>,
        needle_drop: bool,
    ) {
        self.start_track(track_id, path, fallback_duration_secs);
        if needle_drop
            && self.current_track_id == Some(track_id)
            && self.total_duration > Duration::from_secs(20)
        {
            let frac = (self.needle_drop_percent.clamp(5, 80) as f64) / 100.0;
            self.seek_fraction(frac);
        }
    }

    fn start_track(&mut self, track_id: i64, path: &Path, fallback_duration_secs: Option<f64>) {
        self.stop();

        if !path.exists() {
            self.last_error = Some(format!("Audio file not found: {}", path.display()));
            return;
        }

        if let Err(err) = self.ensure_stream() {
            self.last_error = Some(format!("Audio output error: {err}"));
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

        let total_dur = decoder
            .total_duration()
            .or_else(|| {
                fallback_duration_secs
                    .filter(|&s| s > 0.0)
                    .map(Duration::from_secs_f64)
            })
            .unwrap_or_else(|| Duration::from_secs(1));

        let Some((_, ref handle)) = self.stream else {
            return;
        };

        let sink = match Sink::try_new(handle) {
            Ok(s) => s,
            Err(err) => {
                // Retry once by reopening the default stream in case Windows audio endpoint changed
                self.stream = None;
                if let Err(reopen_err) = self.ensure_stream() {
                    self.last_error = Some(format!("Playback error: {err} ({reopen_err})"));
                    return;
                }
                let Some((_, ref new_handle)) = self.stream else {
                    return;
                };
                match Sink::try_new(new_handle) {
                    Ok(s) => s,
                    Err(e2) => {
                        self.last_error = Some(format!("Playback error: {e2}"));
                        return;
                    }
                }
            }
        };

        let declick = Arc::new(DeclickControl::default());
        let wrapped = DeclickSource::new(decoder, Arc::clone(&declick));

        sink.set_volume(if self.muted { 0.0 } else { self.volume });
        sink.append(wrapped);
        sink.play();

        self.sink = Some(sink);
        self.declick = Some(declick);
        self.scrub_preview_secs = None;
        self.current_track_id = Some(track_id);
        self.current_path = Some(path.to_path_buf());
        self.fallback_duration_secs = fallback_duration_secs;
        self.total_duration = total_dur.max(Duration::from_millis(100));
        self.is_paused = false;
    }

    fn ensure_stream(&mut self) -> Result<(), String> {
        if self.stream.is_some() {
            return Ok(());
        }

        if let Some(ref target_name) = self.selected_device {
            let host = rodio::cpal::default_host();
            if let Ok(devices) = host.output_devices() {
                for dev in devices {
                    if dev.name().ok().as_deref() == Some(target_name.as_str()) {
                        match OutputStream::try_from_device(&dev) {
                            Ok(pair) => {
                                self.stream = Some(pair);
                                return Ok(());
                            }
                            Err(err) => {
                                self.last_error = Some(format!(
                                    "Could not open '{target_name}' ({err}); falling back to System Default"
                                ));
                                break;
                            }
                        }
                    }
                }
            }
        }

        let pair = OutputStream::try_default().map_err(|e| e.to_string())?;
        self.stream = Some(pair);
        Ok(())
    }

    pub fn toggle_pause(&mut self) {
        let Some(ref sink) = self.sink else {
            return;
        };
        if self.is_paused {
            if let Some(ref ctrl) = self.declick {
                ctrl.request_fade_in();
            }
            sink.play();
            self.is_paused = false;
        } else {
            if let Some(ref ctrl) = self.declick {
                ctrl.request_fade_out();
                std::thread::sleep(Duration::from_millis(FADE_OUT_MS as u64 + 2));
            }
            sink.pause();
            self.is_paused = true;
        }
    }

    pub fn seek(&mut self, target: Duration) {
        self.scrub_preview_secs = None;
        let Some(ref sink) = self.sink else {
            return;
        };
        if !self.is_paused {
            if let Some(ref ctrl) = self.declick {
                ctrl.request_fade_out();
                std::thread::sleep(Duration::from_millis(FADE_OUT_MS as u64 + 2));
            }
        }
        let clamped = target.min(self.total_duration);
        if let Err(err) = sink.try_seek(clamped) {
            if let Some(ref ctrl) = self.declick {
                ctrl.fade_out_requested.store(false, Ordering::Release);
            }
            self.last_error = Some(format!("Seek not supported on this track: {err}"));
        }
    }

    pub fn seek_relative(&mut self, delta_secs: f64) {
        if self.sink.is_none() {
            return;
        }
        let cur = self.position().as_secs_f64();
        let max_s = self.total_duration.as_secs_f64().max(0.0);
        let next = (cur + delta_secs).clamp(0.0, max_s);
        self.seek(Duration::from_secs_f64(next));
    }

    pub fn seek_fraction(&mut self, frac: f64) {
        if self.sink.is_none() {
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

    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            if !self.is_paused {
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

    /// Polls playback completion. Returns `Some(track_id)` only when a track finishes naturally.
    pub fn poll(&mut self) -> Option<i64> {
        let finished = self.sink.as_ref().is_some_and(|s| s.empty());
        if finished {
            let finished_id = self.current_track_id;
            self.stop();
            finished_id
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
        self.sink
            .as_ref()
            .map(|s| s.get_pos().min(self.total_duration))
            .unwrap_or(Duration::ZERO)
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
    id_salt: impl std::hash::Hash,
    slider_width: f32,
    audio: &mut AudioPlayer,
) -> bool {
    let mut interacted = false;

    ui.add_space(6.0);
    let pause_icon = if audio.is_paused() { "▶" } else { "||" };
    if ui
        .small_button(pause_icon)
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

    ui.push_id(id_salt, |ui| {
        ui.style_mut().spacing.slider_width = slider_width;
        let slider = ui.add(egui::Slider::new(&mut pos_secs, 0.0..=total_secs).show_value(false));
        if slider.dragged() {
            audio.set_scrub_preview(pos_secs);
            interacted = true;
        } else if slider.drag_stopped() || slider.changed() {
            audio.commit_scrub(pos_secs);
            interacted = true;
        }
        if slider.clicked() {
            interacted = true;
        }
    });

    ui.label(
        RichText::new(format!(
            "{} / {}",
            format_mm_ss(pos_secs),
            format_mm_ss(total_secs)
        ))
        .monospace()
        .size(11.0)
        .color(accent_cyan()),
    );

    if !audio.is_paused() {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }

    interacted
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
}
