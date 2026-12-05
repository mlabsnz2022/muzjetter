use std::collections::BTreeSet;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};

pub struct AudioPlayer {
    selected_device: Option<String>,
    volume: f32,
    stream: Option<(OutputStream, OutputStreamHandle)>,
    sink: Option<Sink>,
    current_track_id: Option<i64>,
    current_path: Option<PathBuf>,
    fallback_duration_secs: Option<f64>,
    total_duration: Duration,
    is_paused: bool,
    muted: bool,
    last_error: Option<String>,
}

impl AudioPlayer {
    pub fn new(device_name: Option<String>, volume: f32) -> Self {
        Self {
            selected_device: device_name,
            volume: volume.clamp(0.0, 1.0),
            stream: None,
            sink: None,
            current_track_id: None,
            current_path: None,
            fallback_duration_secs: None,
            total_duration: Duration::from_secs(1),
            is_paused: false,
            muted: false,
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

    pub fn toggle_track(&mut self, track_id: i64, path: &Path, fallback_duration_secs: Option<f64>) {
        if self.current_track_id == Some(track_id) {
            self.stop();
            return;
        }
        self.start_track(track_id, path, fallback_duration_secs);
    }

    /// Always starts playback of `track_id`, optionally jumping to 25% ("needle-drop") for tracks > 20s.
    pub fn play_track(
        &mut self,
        track_id: i64,
        path: &Path,
        fallback_duration_secs: Option<f64>,
        needle_drop_25: bool,
    ) {
        self.start_track(track_id, path, fallback_duration_secs);
        if needle_drop_25
            && self.current_track_id == Some(track_id)
            && self.total_duration > Duration::from_secs(20)
        {
            self.seek_fraction(0.25);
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

        sink.set_volume(if self.muted { 0.0 } else { self.volume });
        sink.append(decoder);
        sink.play();

        self.sink = Some(sink);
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
            sink.play();
            self.is_paused = false;
        } else {
            sink.pause();
            self.is_paused = true;
        }
    }

    pub fn seek(&mut self, target: Duration) {
        let Some(ref sink) = self.sink else {
            return;
        };
        let clamped = target.min(self.total_duration);
        if let Err(err) = sink.try_seek(clamped) {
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

    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.current_track_id = None;
        self.current_path = None;
        self.fallback_duration_secs = None;
        self.is_paused = false;
    }

    pub fn shutdown(&mut self) {
        self.stop();
        self.stream = None;
    }

    pub fn poll(&mut self) {
        let finished = self.sink.as_ref().is_some_and(|s| s.empty());
        if finished {
            self.stop();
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
