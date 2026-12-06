use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use anyhow::{anyhow, Context, Result};
use lofty::file::TaggedFileExt;
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, TagType};
use regex::Regex;
use serde::{Deserialize, Serialize};
use tract_onnx::prelude::*;

use crate::audio_dsp::{
    decode_audio_to_mono_native, extract_fakeprint_features, sinc_resample_hann,
    FAKEPRINT_FEATURES, TARGET_SAMPLE_RATE,
};
use crate::db::CatalogDb;
use crate::events::{EngineEvent, TaskKind, TaskProgress};
use crate::organizer::{
    edit_tracks_tags, reassign_tracks_genre, TrackReassignResult, TrackTagEditResult,
};
use crate::regene::{download_with_fallback, models_dir, ReGenreScope, TagEditPatch, TagFieldEdit};

pub const AI_MODEL_FILENAME: &str = "ai_music_detector.onnx";
pub const AI_DETECTOR_MODEL_NAME: &str = "lofcz/ai-music-detector (Fakeprint ONNX)";

const HF_AI_MODEL_URL: &str =
    "https://huggingface.co/lofcz/ai-music-detector/resolve/main/ai_music_detector.onnx";
const GH_AI_MODEL_MIRROR_URL: &str =
    "https://raw.githubusercontent.com/lofcz/ai-music-detector/master/src/models/ai_music_detector.onnx";

pub const LIKELY_AI_THRESHOLD: f32 = 0.70;
pub const UNCERTAIN_THRESHOLD: f32 = 0.35;
const MAX_DECODE_SECS: f64 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiVerdict {
    LikelyAi,
    Uncertain,
    LikelyHuman,
}

impl AiVerdict {
    pub fn from_probability(prob: f32) -> Self {
        if prob >= LIKELY_AI_THRESHOLD {
            Self::LikelyAi
        } else if prob >= UNCERTAIN_THRESHOLD {
            Self::Uncertain
        } else {
            Self::LikelyHuman
        }
    }

    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::LikelyAi => "LikelyAi",
            Self::Uncertain => "Uncertain",
            Self::LikelyHuman => "LikelyHuman",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "LikelyAi" => Self::LikelyAi,
            "Uncertain" => Self::Uncertain,
            _ => Self::LikelyHuman,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LikelyAi => "Likely AI",
            Self::Uncertain => "Uncertain",
            Self::LikelyHuman => "Likely Human",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiTrackAnalysis {
    pub ai_probability: f32,
    pub peak_freqs_hz: Vec<f32>,
    pub max_residue_db: f32,
    pub duration_secs: f64,
    pub tag_hint: Option<String>,
    pub evidence: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiScanSummary {
    pub analyzed_count: usize,
    pub likely_ai_count: usize,
    pub uncertain_count: usize,
    pub likely_human_count: usize,
    pub error_count: usize,
    pub cancelled: bool,
}

pub trait AiAudioAnalyzer: Send + Sync {
    fn model_name(&self) -> &str;
    fn analyze_audio(&self, audio_path: &Path) -> Result<AiTrackAnalysis>;
}

pub fn ai_detector_model_path() -> PathBuf {
    models_dir().join(AI_MODEL_FILENAME)
}

pub fn is_ai_detector_model_installed() -> bool {
    let p = ai_detector_model_path();
    p.is_file()
        && std::fs::metadata(&p)
            .map(|m| m.len() > 4_000)
            .unwrap_or(false)
}

/// Downloads `ai_music_detector.onnx` (~15 KB) into `%APPDATA%\MuzJetter\config\models\`.
pub fn download_ai_detector_model<F>(cancel: &AtomicBool, mut on_progress: F) -> Result<()>
where
    F: FnMut(u64, u64, &str),
{
    let dir = models_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create models dir {}", dir.display()))?;
    let dest = ai_detector_model_path();
    download_with_fallback(
        &[HF_AI_MODEL_URL, GH_AI_MODEL_MIRROR_URL],
        &dest,
        "Downloading AI Detector ONNX model (~15 KB)…",
        cancel,
        &mut on_progress,
    )
}

pub type AiTypedPlan = TypedSimplePlan;

/// Pure-Rust ONNX fakeprint classifier (`lofcz/ai-music-detector`) built on `tract-onnx`.
pub struct FakeprintOnnxAnalyzer {
    model: std::sync::Arc<AiTypedPlan>,
    model_id: String,
}

impl FakeprintOnnxAnalyzer {
    pub fn load_default() -> Result<Self> {
        Self::load_from_path(&ai_detector_model_path())
    }

    pub fn load_from_path(onnx_path: &Path) -> Result<Self> {
        if !onnx_path.is_file() {
            return Err(anyhow!(
                "AI Detector ONNX model not found at {}. Click 'Download AI Detector Model' first.",
                onnx_path.display()
            ));
        }

        let inf_model = tract_onnx::onnx()
            .model_for_path(onnx_path)
            .with_context(|| format!("Failed to load ONNX model {}", onnx_path.display()))?;
        let typed = match inf_model.clone().into_typed() {
            Ok(t) => t,
            Err(_) => {
                let fact = InferenceFact::dt_shape(
                    f32::datum_type(),
                    tvec!(1, FAKEPRINT_FEATURES),
                );
                inf_model
                    .with_input_fact(0, fact)
                    .with_context(|| "Failed to bind AI Detector input shape [1, 3585]")?
                    .into_typed()
                    .with_context(|| "Failed to convert AI Detector ONNX graph into typed model")?
            }
        };
        let optimized = typed
            .into_optimized()
            .with_context(|| "Failed to optimize AI Detector ONNX graph")?;
        let runnable = optimized
            .into_runnable()
            .with_context(|| "Failed to compile AI Detector runnable plan")?;

        Ok(Self {
            model: runnable,
            model_id: AI_DETECTOR_MODEL_NAME.to_string(),
        })
    }

    pub fn infer_fakeprint(&self, features: &[f32]) -> Result<f32> {
        let len = features.len();
        let tensor = Tensor::from_shape(&[1, len], features)
            .with_context(|| "Failed to construct fakeprint tensor")?;
        let outputs = self
            .model
            .run(tvec!(tensor.into()))
            .with_context(|| "AI Detector ONNX inference failed")?;
        let out_tensor = outputs
            .first()
            .ok_or_else(|| anyhow!("AI Detector ONNX model produced 0 outputs"))?;
        let slice = out_tensor
            .try_as_plain_ram()
            .and_then(|v| v.as_slice::<f32>())
            .with_context(|| "AI Detector output tensor was not float32")?;
        let prob = slice
            .first()
            .copied()
            .ok_or_else(|| anyhow!("Empty output from AI Detector ONNX model"))?;
        Ok(prob.clamp(0.0, 1.0))
    }
}

impl AiAudioAnalyzer for FakeprintOnnxAnalyzer {
    fn model_name(&self) -> &str {
        &self.model_id
    }

    fn analyze_audio(&self, audio_path: &Path) -> Result<AiTrackAnalysis> {
        let (mono_native, native_sr, duration_secs) =
            decode_audio_to_mono_native(audio_path, Some(MAX_DECODE_SECS))?;
        let samples_16k = if native_sr == TARGET_SAMPLE_RATE {
            mono_native
        } else {
            sinc_resample_hann(&mono_native, native_sr, TARGET_SAMPLE_RATE)
        };
        let fp = extract_fakeprint_features(&samples_16k)?;
        let ai_probability = self.infer_fakeprint(&fp.features)?;
        let tag_hint = inspect_ai_tag_hint(audio_path);
        let evidence = build_evidence_summary(
            ai_probability,
            &fp.peak_freqs_hz,
            fp.max_residue_db,
            duration_secs,
            tag_hint.as_deref(),
        );

        Ok(AiTrackAnalysis {
            ai_probability,
            peak_freqs_hz: fp.peak_freqs_hz,
            max_residue_db: fp.max_residue_db,
            duration_secs,
            tag_hint,
            evidence,
        })
    }
}

fn build_evidence_summary(
    prob: f32,
    peak_freqs_hz: &[f32],
    max_residue_db: f32,
    duration_secs: f64,
    tag_hint: Option<&str>,
) -> String {
    let mut parts = Vec::new();
    if peak_freqs_hz.is_empty() {
        parts.push(format!(
            "Max spectral residue {:.1} dB (score {:.1}%)",
            max_residue_db,
            prob * 100.0
        ));
    } else {
        let freqs: Vec<String> = peak_freqs_hz
            .iter()
            .map(|hz| format!("{:.2} kHz", hz / 1000.0))
            .collect();
        parts.push(format!(
            "Vocoder peaks near {} (+{:.1} dB residue)",
            freqs.join(", "),
            max_residue_db
        ));
    }
    if duration_secs < 10.0 {
        parts.push(format!("Short clip ({:.1}s < 10s recommended)", duration_secs));
    }
    if let Some(hint) = tag_hint {
        parts.push(format!("Tag hint: {hint}"));
    }
    parts.join(" • ")
}

static AI_TAG_REGEX: OnceLock<Regex> = OnceLock::new();

fn ai_tag_regex() -> &'static Regex {
    AI_TAG_REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)\b(suno|udio|riffusion|mubert|boomy|soundraw|beatoven|aiva|musicgen|stable\s+audio|ai[- ]generated)\b",
        )
        .expect("valid AI tag regex")
    })
}

/// Checks text fields with word-boundary matching so words like "Studio" never trigger "udio".
pub fn inspect_ai_tag_hint_from_text(fields: &[&str]) -> Option<String> {
    let re = ai_tag_regex();
    for raw in fields {
        if let Some(m) = re.find(raw) {
            return Some(m.as_str().to_string());
        }
    }
    None
}

/// Inspects embedded audio tags (ID3v2, RIFF INFO, APEv2, Vorbis/MP4) for AI generator strings.
pub fn inspect_ai_tag_hint(audio_path: &Path) -> Option<String> {
    let tagged_file = Probe::open(audio_path).ok()?.read().ok()?;
    let mut text_vals: Vec<String> = Vec::new();

    for tag_type in [
        TagType::Id3v2,
        TagType::RiffInfo,
        TagType::Id3v1,
        TagType::Ape,
        TagType::VorbisComments,
        TagType::Mp4Ilst,
    ] {
        if let Some(tag) = tagged_file.tag(tag_type) {
            collect_tag_strings(tag, &mut text_vals);
        }
    }
    if text_vals.is_empty() {
        if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
            collect_tag_strings(tag, &mut text_vals);
        }
    }

    let refs: Vec<&str> = text_vals.iter().map(String::as_str).collect();
    inspect_ai_tag_hint_from_text(&refs)
}

fn collect_tag_strings(tag: &lofty::tag::Tag, out: &mut Vec<String>) {
    if let Some(v) = tag.artist() {
        out.push(v.to_string());
    }
    if let Some(v) = tag.title() {
        out.push(v.to_string());
    }
    if let Some(v) = tag.album() {
        out.push(v.to_string());
    }
    if let Some(v) = tag.comment() {
        out.push(v.to_string());
    }
    if let Some(v) = tag.genre() {
        out.push(v.to_string());
    }
    for key in [
        ItemKey::EncoderSoftware,
        ItemKey::EncodedBy,
        ItemKey::Publisher,
        ItemKey::CopyrightMessage,
    ] {
        if let Some(v) = tag.get_string(&key) {
            out.push(v.to_string());
        }
    }
}

/// Scans library tracks matching `scope` with `analyzer` and persists verdicts in SQLite.
pub fn run_ai_detection_scan<F>(
    db: &CatalogDb,
    analyzer: &dyn AiAudioAnalyzer,
    scope: &ReGenreScope,
    force_rescan: bool,
    hide_loops: bool,
    cancel_flag: &AtomicBool,
    mut on_event: F,
) -> Result<AiScanSummary>
where
    F: FnMut(EngineEvent),
{
    let candidates = db.list_tracks_for_ai_scan(scope, force_rescan, hide_loops)?;
    let total = candidates.len() as u64;
    let mut summary = AiScanSummary::default();

    if candidates.is_empty() {
        on_event(EngineEvent::TaskUpdated(TaskProgress {
            kind: TaskKind::DetectingAi,
            completed: 0,
            total: 0,
            current_item: String::new(),
            detail: "No matching tracks need AI analysis.".to_string(),
        }));
        on_event(EngineEvent::TaskCleared(TaskKind::DetectingAi));
        return Ok(summary);
    }

    let model_name = analyzer.model_name();

    for (idx, track) in candidates.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }

        on_event(EngineEvent::TaskUpdated(TaskProgress {
            kind: TaskKind::DetectingAi,
            completed: idx as u64,
            total,
            current_item: track.file_name.clone(),
            detail: format!("Analyzing fakeprints ({}/{total})", idx + 1),
        }));

        let p = Path::new(&track.file_path);
        if !p.is_file() {
            summary.error_count += 1;
            continue;
        }

        match analyzer.analyze_audio(p) {
            Ok(analysis) => {
                let verdict = AiVerdict::from_probability(analysis.ai_probability);
                db.upsert_ai_detection(track.id, &analysis, verdict, model_name)?;
                summary.analyzed_count += 1;
                match verdict {
                    AiVerdict::LikelyAi => summary.likely_ai_count += 1,
                    AiVerdict::Uncertain => summary.uncertain_count += 1,
                    AiVerdict::LikelyHuman => summary.likely_human_count += 1,
                }
            }
            Err(_) => {
                summary.error_count += 1;
            }
        }
    }

    on_event(EngineEvent::TaskCleared(TaskKind::DetectingAi));

    let msg = format!(
        "AI scan analyzed {} track(s): {} Likely AI, {} Uncertain, {} Likely Human{}",
        summary.analyzed_count,
        summary.likely_ai_count,
        summary.uncertain_count,
        summary.likely_human_count,
        if summary.error_count > 0 {
            format!(", {} errors", summary.error_count)
        } else {
            String::new()
        }
    );
    let _ = db.log_activity("info", "ai_detect_scan", &msg, None, None, None);

    Ok(summary)
}

/// Moves selected tracks into `<output_dir>/AI_GENERATED/`.
pub fn move_tracks_to_ai_folder(
    db: &CatalogDb,
    output_dir: &Path,
    track_ids: &[i64],
) -> Vec<TrackReassignResult> {
    reassign_tracks_genre(db, output_dir, track_ids, "AI_GENERATED")
}

/// Tags selected tracks in place by appending `[AI?]` to their Comment tag without moving any files.
pub fn tag_tracks_as_ai_in_place(db: &CatalogDb, track_ids: &[i64]) -> Vec<TrackTagEditResult> {
    let mut results = Vec::with_capacity(track_ids.len());
    for &id in track_ids {
        let existing_comment = db
            .get_track_by_id(id)
            .ok()
            .flatten()
            .and_then(|t| t.comment)
            .unwrap_or_default();
        let trimmed = existing_comment.trim();
        let updated_comment = if trimmed.to_ascii_lowercase().contains("[ai?]") {
            trimmed.to_string()
        } else if trimmed.is_empty() {
            "[AI?]".to_string()
        } else {
            format!("{trimmed} [AI?]")
        };
        let patch = TagEditPatch {
            comment: TagFieldEdit::Set(updated_comment),
            ..Default::default()
        };
        results.extend(edit_tracks_tags(db, &[id], &patch));
    }
    results
}
