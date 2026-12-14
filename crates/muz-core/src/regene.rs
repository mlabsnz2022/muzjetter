use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, TagType};
use serde::{Deserialize, Serialize};
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::infer::Factoid;

use crate::audio_dsp::{
    decode_audio_window_to_mono_16khz, extract_effnet_mel_patches, NUM_MEL_BANDS, PATCH_FRAMES,
};
use crate::config::AppConfig;
use crate::db::{file_mtime_epoch, CatalogDb};
use crate::dedupe::{compute_blake3, unique_destination_path};
use crate::events::{EngineEvent, TaskKind, TaskProgress};
use crate::genre::{sanitize_windows_folder_name, GenreEngine};
use crate::organizer::safe_move_file;

const MODEL_ONNX_FILENAME: &str = "discogs-effnet-bsdynamic-1.onnx";
const MODEL_JSON_FILENAME: &str = "discogs-effnet-bsdynamic-1.json";

const ESSENTIA_ONNX_URL: &str =
    "https://essentia.upf.edu/models/feature-extractors/discogs-effnet/discogs-effnet-bsdynamic-1.onnx";
const ESSENTIA_JSON_URL: &str =
    "https://essentia.upf.edu/models/feature-extractors/discogs-effnet/discogs-effnet-bsdynamic-1.json";

const HF_ONNX_MIRROR_URL: &str =
    "https://huggingface.co/Heyian/discogs-effnet-onnx/resolve/main/discogs-effnet-bsdynamic-1.onnx";
const HF_JSON_MIRROR_URL: &str =
    "https://huggingface.co/Heyian/discogs-effnet-onnx/resolve/main/genre_discogs400-discogs-effnet-1.json";

/// A ranked genre prediction produced by an audio analyzer (Phase 2: Re-genre).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenrePrediction {
    pub genre: String,
    pub confidence: f32,
}

/// User or engine decision on a Phase 2 Re-genre proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReGenreDecision {
    Pending,
    Approved,
    Overridden(String),
    KeptOriginal,
    Matched,
    Applied,
}

impl ReGenreDecision {
    pub fn as_db_str(&self) -> String {
        match self {
            Self::Pending => "Pending".to_string(),
            Self::Approved => "Approved".to_string(),
            Self::Overridden(g) => format!("Overridden:{g}"),
            Self::KeptOriginal => "KeptOriginal".to_string(),
            Self::Matched => "Matched".to_string(),
            Self::Applied => "Applied".to_string(),
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        if let Some(rest) = s.strip_prefix("Overridden:") {
            Self::Overridden(rest.to_string())
        } else {
            match s {
                "Approved" => Self::Approved,
                "KeptOriginal" => Self::KeptOriginal,
                "Matched" => Self::Matched,
                "Applied" => Self::Applied,
                _ => Self::Pending,
            }
        }
    }
}

/// Scope filter for running Re-genre audio analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReGenreScope {
    AllLibrary,
    SortedOnly,
    UnknownOnly,
    Genre(String),
    TrackIds(Vec<i64>),
}

impl ReGenreScope {
    pub fn label(&self) -> String {
        match self {
            Self::AllLibrary => "All Library Tracks".to_string(),
            Self::SortedOnly => "Sorted Tracks Only".to_string(),
            Self::UnknownOnly => "UNKNOWN Folder Only".to_string(),
            Self::Genre(g) => format!("Genre: {g}"),
            Self::TrackIds(ids) => format!("{} Selected Track(s)", ids.len()),
        }
    }
}

/// Proposed genre correction comparing embedded ID3/RIFF genre against audio analysis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReGenreProposal {
    pub track_id: i64,
    pub current_genre: String,
    pub proposed_genre: String,
    pub confidence: f32,
    pub runner_ups: Vec<GenrePrediction>,
    pub analyzer_model: String,
    pub decision: ReGenreDecision,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReGenreAnalysisSummary {
    pub analyzed_count: usize,
    pub matched_count: usize,
    pub flagged_count: usize,
    pub low_confidence_skipped: usize,
    pub error_count: usize,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
pub struct ReGenreApplyResult {
    pub proposal_id: i64,
    pub track_id: i64,
    pub success: bool,
    pub new_path: Option<PathBuf>,
    pub new_genre: String,
    pub error: Option<String>,
}

/// Extension trait for Phase 2 ("Re-genre") local audio analysis (e.g. ONNX Discogs-EffNet).
pub trait GenreAnalyzer: Send + Sync {
    fn model_name(&self) -> &str;
    fn analyze_audio(&self, audio_path: &Path) -> Result<Vec<GenrePrediction>>;
}

pub fn models_dir() -> PathBuf {
    AppConfig::data_dir().join("models")
}

pub fn model_paths() -> (PathBuf, PathBuf) {
    let dir = models_dir();
    (dir.join(MODEL_ONNX_FILENAME), dir.join(MODEL_JSON_FILENAME))
}

pub fn is_model_installed() -> bool {
    let (onnx, json) = model_paths();
    onnx.is_file()
        && json.is_file()
        && fs::metadata(&onnx).map(|m| m.len() > 1_000_000).unwrap_or(false)
        && fs::metadata(&json).map(|m| m.len() > 500).unwrap_or(false)
}

/// Downloads the Essentia Discogs-EffNet ONNX model (~18 MB) and 400-class JSON schema
/// into `%APPDATA%\MuzJetter\config\models\`.
pub fn download_effnet_model<F>(cancel: &AtomicBool, mut on_progress: F) -> Result<()>
where
    F: FnMut(u64, u64, &str),
{
    let dir = models_dir();
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create models dir {}", dir.display()))?;
    let (onnx_dest, json_dest) = model_paths();

    download_with_fallback(
        &[ESSENTIA_JSON_URL, HF_JSON_MIRROR_URL],
        &json_dest,
        "Downloading genre taxonomy (JSON)…",
        cancel,
        &mut on_progress,
    )?;

    download_with_fallback(
        &[ESSENTIA_ONNX_URL, HF_ONNX_MIRROR_URL],
        &onnx_dest,
        "Downloading Discogs-EffNet ONNX weights (~18 MB)…",
        cancel,
        &mut on_progress,
    )?;

    Ok(())
}

pub(crate) fn download_with_fallback<F>(
    urls: &[&str],
    dest: &Path,
    label: &str,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(u64, u64, &str),
{
    let mut last_err = None;
    for url in urls {
        match download_single_file(url, dest, label, cancel, on_progress) {
            Ok(()) => return Ok(()),
            Err(err) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(err);
                }
                last_err = Some(err);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("No download URLs configured")))
}

fn download_single_file<F>(
    url: &str,
    dest: &Path,
    label: &str,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(u64, u64, &str),
{
    let resp = ureq::get(url)
        .timeout(std::time::Duration::from_secs(60))
        .call()
        .with_context(|| format!("HTTP request failed for {url}"))?;

    let total_bytes: u64 = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let tmp_path = dest.with_extension("download.part");
    let res = (|| -> Result<()> {
        let mut reader = resp.into_reader();
        let mut out = File::create(&tmp_path)?;
        let mut buf = [0u8; 32 * 1024];
        let mut downloaded = 0u64;

        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(anyhow!("Download cancelled by user"));
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            downloaded += n as u64;
            on_progress(downloaded, total_bytes, label);
        }
        out.sync_all()?;
        if downloaded == 0 {
            return Err(anyhow!("Downloaded 0 bytes from {url}"));
        }
        Ok(())
    })();

    if let Err(err) = res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp_path, dest)?;
    Ok(())
}

#[derive(Deserialize)]
struct DiscogsMetadataJson {
    classes: Vec<String>,
}

#[derive(Clone)]
struct CachedEffNetCore {
    onnx_path: PathBuf,
    json_path: PathBuf,
    onnx_len: u64,
    onnx_mtime: Option<i64>,
    model: Arc<TypedSimplePlan>,
    classes: Arc<Vec<String>>,
    input_rank: usize,
    prediction_output_idx: usize,
    supports_dynamic_batch: bool,
}

static EFFNET_MODEL_CACHE: OnceLock<Mutex<Option<CachedEffNetCore>>> = OnceLock::new();

/// Pure-Rust local ONNX genre classifier using MTG Essentia's `discogs-effnet-bsdynamic-1.onnx`.
pub struct DiscogsEffNetAnalyzer {
    model: Arc<TypedSimplePlan>,
    classes: Arc<Vec<String>>,
    input_rank: usize,
    prediction_output_idx: usize,
    supports_dynamic_batch: bool,
    genre_engine: GenreEngine,
}

impl DiscogsEffNetAnalyzer {
    pub fn load_default(genre_engine: GenreEngine) -> Result<Self> {
        let (onnx_path, json_path) = model_paths();
        Self::load_from_paths(&onnx_path, &json_path, genre_engine)
    }

    pub fn load_default_cached(genre_engine: GenreEngine) -> Result<Self> {
        let (onnx_path, json_path) = model_paths();
        let onnx_len = fs::metadata(&onnx_path).map(|m| m.len()).unwrap_or(0);
        let onnx_mtime = file_mtime_epoch(&onnx_path);

        let lock = EFFNET_MODEL_CACHE.get_or_init(|| Mutex::new(None));
        if let Some(cached) = lock.lock().unwrap().as_ref() {
            if cached.onnx_path == onnx_path
                && cached.json_path == json_path
                && cached.onnx_len == onnx_len
                && cached.onnx_mtime == onnx_mtime
            {
                return Ok(Self {
                    model: cached.model.clone(),
                    classes: cached.classes.clone(),
                    input_rank: cached.input_rank,
                    prediction_output_idx: cached.prediction_output_idx,
                    supports_dynamic_batch: cached.supports_dynamic_batch,
                    genre_engine,
                });
            }
        }

        let loaded = Self::load_from_paths(&onnx_path, &json_path, genre_engine.clone())?;
        *lock.lock().unwrap() = Some(CachedEffNetCore {
            onnx_path,
            json_path,
            onnx_len,
            onnx_mtime,
            model: loaded.model.clone(),
            classes: loaded.classes.clone(),
            input_rank: loaded.input_rank,
            prediction_output_idx: loaded.prediction_output_idx,
            supports_dynamic_batch: loaded.supports_dynamic_batch,
        });
        Ok(loaded)
    }

    pub fn load_from_paths(
        onnx_path: &Path,
        json_path: &Path,
        genre_engine: GenreEngine,
    ) -> Result<Self> {
        let json_raw = fs::read_to_string(json_path)
            .with_context(|| format!("Failed to read model labels at {}", json_path.display()))?;
        let meta: DiscogsMetadataJson = serde_json::from_str(&json_raw)
            .with_context(|| format!("Invalid model JSON at {}", json_path.display()))?;
        if meta.classes.is_empty() {
            return Err(anyhow!("Model JSON contains 0 classes"));
        }

        let inf_model = tract_onnx::onnx()
            .model_for_path(onnx_path)
            .with_context(|| format!("Failed to load ONNX model at {}", onnx_path.display()))?;

        let input_rank = inf_model
            .input_fact(0)
            .ok()
            .and_then(|f| f.shape.rank().concretize())
            .map(|r| r as usize)
            .unwrap_or(3);

        // Preserve any existing symbolic batch dimension (e.g. `Sym(batch_size)`) during type
        // inference; only force a static input fact if the model has underspecified input dims.
        let mut supports_dynamic_batch = false;
        let typed = match inf_model.clone().into_typed() {
            Ok(t) => {
                supports_dynamic_batch = t
                    .input_fact(0)
                    .ok()
                    .and_then(|f| f.shape.first().map(|d| d.to_i64().is_err()))
                    .unwrap_or(false);
                t
            }
            Err(_) => {
                let input_fact = if input_rank == 4 {
                    InferenceFact::dt_shape(
                        f32::datum_type(),
                        tvec!(1, 1, PATCH_FRAMES, NUM_MEL_BANDS),
                    )
                } else {
                    InferenceFact::dt_shape(
                        f32::datum_type(),
                        tvec!(1, PATCH_FRAMES, NUM_MEL_BANDS),
                    )
                };
                inf_model
                    .with_input_fact(0, input_fact)
                    .context("Failed to bind EffNet input shape")?
                    .into_typed()
                    .context("Failed to infer EffNet tensor types")?
            }
        };

        let num_classes = meta.classes.len();
        let mut prediction_output_idx = 0usize;
        for idx in 0..typed.outputs.len() {
            if let Ok(fact) = typed.outlet_fact(typed.outputs[idx]) {
                if fact.shape.iter().any(|d| d.to_i64().ok() == Some(num_classes as i64)) {
                    prediction_output_idx = idx;
                    break;
                }
            }
        }

        let runnable = typed
            .into_optimized()
            .context("Failed to optimize ONNX graph")?
            .into_runnable()
            .context("Failed to compile runnable ONNX plan")?;

        Ok(Self {
            model: runnable,
            classes: Arc::new(meta.classes),
            input_rank,
            prediction_output_idx,
            supports_dynamic_batch,
            genre_engine,
        })
    }

    fn infer_patch(&self, patch: Vec<f32>) -> Result<Vec<f32>> {
        let tensor: Tensor = if self.input_rank == 4 {
            tract_ndarray::Array4::from_shape_vec(
                (1, 1, PATCH_FRAMES, NUM_MEL_BANDS),
                patch,
            )?
            .into()
        } else {
            tract_ndarray::Array3::from_shape_vec(
                (1, PATCH_FRAMES, NUM_MEL_BANDS),
                patch,
            )?
            .into()
        };

        let outputs = self.model.run(tvec!(tensor.into()))?;
        let out_tensor = outputs
            .get(self.prediction_output_idx)
            .ok_or_else(|| anyhow!("Missing prediction output tensor"))?;
        let plain = out_tensor.try_as_plain_ram()?;
        let slice = plain.as_slice::<f32>()?;
        Ok(slice.to_vec())
    }

    fn infer_patches_batch(&self, patches: &[Vec<f32>]) -> Result<Vec<Vec<f32>>> {
        if patches.is_empty() {
            return Ok(Vec::new());
        }
        let batch_len = patches.len();
        let expected_patch_elems = PATCH_FRAMES * NUM_MEL_BANDS;
        if self.supports_dynamic_batch
            && batch_len > 1
            && patches.iter().all(|p| p.len() == expected_patch_elems)
        {
            let mut packed = Vec::with_capacity(batch_len * expected_patch_elems);
            for p in patches {
                packed.extend_from_slice(p);
            }
            let tensor_res: Result<Tensor> = if self.input_rank == 4 {
                tract_ndarray::Array4::from_shape_vec(
                    (batch_len, 1, PATCH_FRAMES, NUM_MEL_BANDS),
                    packed,
                )
                .map(Into::into)
                .map_err(Into::into)
            } else {
                tract_ndarray::Array3::from_shape_vec(
                    (batch_len, PATCH_FRAMES, NUM_MEL_BANDS),
                    packed,
                )
                .map(Into::into)
                .map_err(Into::into)
            };
            if let Ok(tensor) = tensor_res {
                if let Ok(outputs) = self.model.run(tvec!(tensor.into())) {
                    if let Some(out_tensor) = outputs.get(self.prediction_output_idx) {
                        if let Ok(plain) = out_tensor.try_as_plain_ram() {
                            if let Ok(slice) = plain.as_slice::<f32>() {
                                let num_classes = self.classes.len();
                                if slice.len() == batch_len * num_classes {
                                    return Ok(slice
                                        .chunks_exact(num_classes)
                                        .map(|row| row.to_vec())
                                        .collect());
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut rows = Vec::with_capacity(batch_len);
        for p in patches {
            rows.push(self.infer_patch(p.clone())?);
        }
        Ok(rows)
    }

    /// Extracts the top 16 raw Discogs-EffNet400 class activations `(class_idx, avg_score)`
    /// from an already-decoded 16 kHz mono buffer.
    pub fn extract_style_profile_from_16k(
        &self,
        samples_16k: &[f32],
        max_patches: usize,
    ) -> Result<Vec<(u16, f32)>> {
        let patches = extract_effnet_mel_patches(samples_16k, max_patches.max(1));
        if patches.is_empty() {
            return Err(anyhow!("Could not extract mel patches from audio"));
        }

        let num_classes = self.classes.len();
        let mut accum = vec![0.0f64; num_classes];
        let mut ran_patches = 0usize;

        for scores in self.infer_patches_batch(&patches)? {
            if scores.len() == num_classes {
                for (i, &s) in scores.iter().enumerate() {
                    accum[i] += s as f64;
                }
                ran_patches += 1;
            }
        }

        if ran_patches == 0 {
            return Err(anyhow!("ONNX model produced no valid class scores"));
        }

        let mut ranked: Vec<(u16, f32)> = accum
            .into_iter()
            .enumerate()
            .filter_map(|(idx, sum)| {
                let avg = (sum / ran_patches as f64) as f32;
                if avg.is_finite() && avg > 0.0 && idx <= u16::MAX as usize {
                    Some((idx as u16, avg))
                } else {
                    None
                }
            })
            .collect();

        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.truncate(16);
        Ok(ranked)
    }
}

impl GenreAnalyzer for DiscogsEffNetAnalyzer {
    fn model_name(&self) -> &str {
        "Discogs-EffNet400 (ONNX)"
    }

    fn analyze_audio(&self, audio_path: &Path) -> Result<Vec<GenrePrediction>> {
        let (samples_16k, _duration) = decode_audio_window_to_mono_16khz(audio_path, 55.0)?;
        let patches = extract_effnet_mel_patches(&samples_16k, 20);
        if patches.is_empty() {
            return Err(anyhow!("Could not extract mel patches from audio"));
        }

        let num_classes = self.classes.len();
        let mut accum = vec![0.0f64; num_classes];
        let mut ran_patches = 0usize;

        for scores in self.infer_patches_batch(&patches)? {
            if scores.len() == num_classes {
                for (i, &s) in scores.iter().enumerate() {
                    accum[i] += s as f64;
                }
                ran_patches += 1;
            }
        }

        if ran_patches == 0 {
            return Err(anyhow!("ONNX model produced no valid class scores"));
        }

        // Map 400 Discogs labels onto canonical MuzJetter genres, keeping max score per canonical genre
        let mut by_genre: HashMap<String, f32> = HashMap::new();
        for (idx, sum) in accum.into_iter().enumerate() {
            let avg = (sum / ran_patches as f64) as f32;
            if let Some(mapped) = map_discogs_label(&self.classes[idx], &self.genre_engine) {
                by_genre
                    .entry(mapped)
                    .and_modify(|prev| {
                        if avg > *prev {
                            *prev = avg;
                        }
                    })
                    .or_insert(avg);
            }
        }

        let mut ranked: Vec<GenrePrediction> = by_genre
            .into_iter()
            .map(|(genre, confidence)| GenrePrediction { genre, confidence })
            .collect();
        ranked.sort_by(|a, b| {
            b.confidence
                .partial_cmp(&a.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        ranked.truncate(5);
        Ok(ranked)
    }
}

/// Maps a Discogs taxonomy label like `"Electronic---Drum n Bass"` or `"Hip Hop---Boom Bap"`
/// onto a clean canonical MuzJetter genre folder name.
pub fn map_discogs_label(discogs_label: &str, genre_engine: &GenreEngine) -> Option<String> {
    let trimmed = discogs_label.trim();
    if trimmed.is_empty() || trimmed.starts_with("Non-Music---") {
        return None;
    }

    let (broad, sub) = match trimmed.split_once("---") {
        Some((b, s)) => (b.trim(), s.trim()),
        None => ("", trimmed),
    };

    // Custom Discogs taxonomy refinements before generic tag resolution
    let refined = match sub.to_ascii_lowercase().as_str() {
        "drum n bass" => "Drum & Bass",
        "psy-trance" => "Psytrance",
        "synth-pop" => "Synthpop",
        "trip hop" => "Trip-Hop",
        "hip hop" | "pop rap" | "conscious" => "Hip-Hop",
        "rnb/swing" | "contemporary r&b" => "R&B",
        "tech trance" | "hard trance" | "goa trance" => "Trance",
        "deep techno" | "dub techno" => "Techno",
        "minimal" => "Minimal Techno",
        "electro house" => "Electro House",
        "garage house" => "UK Garage",
        _ => sub,
    };

    if let Some(resolved) = genre_engine.resolve_tag_genre(refined) {
        return Some(resolved);
    }

    if !broad.is_empty() {
        if let Some(resolved_broad) = genre_engine.resolve_tag_genre(broad) {
            return Some(resolved_broad);
        }
    }

    let clean = sanitize_windows_folder_name(refined);
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

/// Runs batch Re-genre audio analysis across the selected library scope and saves
/// mismatched proposals (`Pending`) or matching confirmations (`Matched`) to SQLite.
#[allow(clippy::too_many_arguments)]
pub fn run_regene_analysis<A, F>(
    analyzer: &A,
    db: &CatalogDb,
    genre_engine: &GenreEngine,
    scope: ReGenreScope,
    min_confidence: f32,
    force_reanalyze: bool,
    cancel_flag: &AtomicBool,
    mut emit: F,
) -> Result<ReGenreAnalysisSummary>
where
    A: GenreAnalyzer + ?Sized,
    F: FnMut(EngineEvent),
{
    let tracks = db.list_tracks_for_regene(&scope, force_reanalyze)?;
    let total_usize = tracks.len();
    let total = total_usize as u64;
    let mut summary = ReGenreAnalysisSummary::default();

    if tracks.is_empty() {
        emit(EngineEvent::ReGenreAnalysisFinished(summary.clone()));
        return Ok(summary);
    }

    let model_name = analyzer.model_name().to_string();
    emit(EngineEvent::TaskUpdated(TaskProgress {
        kind: TaskKind::AnalyzingAudio,
        completed: 0,
        total,
        current_item: tracks
            .first()
            .map(|t| t.file_name.clone())
            .unwrap_or_default(),
        detail: format!("Analyzing audio (1/{total}) with {model_name}"),
    }));

    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).clamp(1, 6))
        .unwrap_or(2)
        .min(total_usize);
    let next_idx = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, std::result::Result<Vec<GenrePrediction>, String>)>();

    let mut pending_batch: Vec<ReGenreProposal> = Vec::with_capacity(8);

    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..worker_count {
            let idx_ref = &next_idx;
            let tracks_ref = &tracks;
            let tx_w = tx.clone();
            scope.spawn(move || loop {
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                let i = idx_ref.fetch_add(1, Ordering::Relaxed);
                if i >= tracks_ref.len() {
                    break;
                }
                let track = &tracks_ref[i];
                let path = PathBuf::from(&track.file_path);
                let res = if !path.exists() {
                    Err("File not found on disk".to_string())
                } else {
                    analyzer
                        .analyze_audio(&path)
                        .map_err(|err| format!("{err}"))
                };
                let _ = tx_w.send((i, res));
            });
        }
        drop(tx);

        let mut done_count = 0usize;
        let mut last_emit = Instant::now();

        while let Ok(first_msg) = rx.recv() {
            let mut ready = vec![first_msg];
            ready.extend(rx.try_iter());
            let mut last_item_name = String::new();
            let mut created_proposals_in_chunk = 0usize;

            for (idx, res) in ready {
                done_count += 1;
                let track = &tracks[idx];
                last_item_name = track.file_name.clone();

                let preds = match res {
                    Ok(p) => p,
                    Err(err_msg) => {
                        summary.error_count += 1;
                        let path = PathBuf::from(&track.file_path);
                        let _ = db.log_activity(
                            "warn",
                            "regene_analyze_error",
                            &format!("Could not analyze {}: {err_msg}", track.file_name),
                            Some(&path),
                            None,
                            None,
                        );
                        continue;
                    }
                };

                summary.analyzed_count += 1;
                let Some(top) = preds.first().cloned() else {
                    summary.low_confidence_skipped += 1;
                    continue;
                };

                let normalized_current = if track.genre == "UNKNOWN" {
                    "UNKNOWN".to_string()
                } else {
                    genre_engine
                        .resolve_tag_genre(&track.genre)
                        .unwrap_or_else(|| track.genre.clone())
                };

                let is_match = !normalized_current.eq_ignore_ascii_case("UNKNOWN")
                    && normalized_current.eq_ignore_ascii_case(&top.genre);

                if is_match {
                    summary.matched_count += 1;
                    let runner_ups = preds.into_iter().skip(1).take(3).collect();
                    pending_batch.push(ReGenreProposal {
                        track_id: track.id,
                        current_genre: track.genre.clone(),
                        proposed_genre: top.genre,
                        confidence: top.confidence,
                        runner_ups,
                        analyzer_model: model_name.clone(),
                        decision: ReGenreDecision::Matched,
                    });
                    created_proposals_in_chunk += 1;
                } else if top.confidence >= min_confidence {
                    summary.flagged_count += 1;
                    let runner_ups = preds.into_iter().skip(1).take(3).collect();
                    pending_batch.push(ReGenreProposal {
                        track_id: track.id,
                        current_genre: track.genre.clone(),
                        proposed_genre: top.genre,
                        confidence: top.confidence,
                        runner_ups,
                        analyzer_model: model_name.clone(),
                        decision: ReGenreDecision::Pending,
                    });
                    created_proposals_in_chunk += 1;
                } else {
                    summary.low_confidence_skipped += 1;
                }
            }

            if !pending_batch.is_empty() {
                db.upsert_regene_proposals_batch(&pending_batch)?;
                pending_batch.clear();
                for _ in 0..created_proposals_in_chunk {
                    emit(EngineEvent::ReGenreProposalUpdated);
                }
            }

            if done_count == total_usize || last_emit.elapsed() >= Duration::from_millis(80) {
                emit(EngineEvent::TaskUpdated(TaskProgress {
                    kind: TaskKind::AnalyzingAudio,
                    completed: done_count as u64,
                    total,
                    current_item: last_item_name,
                    detail: format!(
                        "Analyzing audio ({}/{total}) with {model_name} ({} workers)",
                        done_count, worker_count
                    ),
                }));
                last_emit = Instant::now();
            }
        }

        if !pending_batch.is_empty() {
            let count = pending_batch.len();
            db.upsert_regene_proposals_batch(&pending_batch)?;
            pending_batch.clear();
            for _ in 0..count {
                emit(EngineEvent::ReGenreProposalUpdated);
            }
        }
        Ok(())
    })?;

    if cancel_flag.load(Ordering::Relaxed) && done_all_incomplete(total_usize, &summary) {
        summary.cancelled = true;
    }

    emit(EngineEvent::TaskCleared(TaskKind::AnalyzingAudio));
    emit(EngineEvent::CatalogChanged);
    emit(EngineEvent::ReGenreAnalysisFinished(summary.clone()));
    Ok(summary)
}

fn done_all_incomplete(total: usize, summary: &ReGenreAnalysisSummary) -> bool {
    (summary.analyzed_count + summary.error_count) < total
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TagFieldEdit {
    #[default]
    Keep,
    Set(String),
    Clear,
}

impl TagFieldEdit {
    pub fn from_optional_input(apply: bool, value: &str) -> Self {
        if !apply {
            return Self::Keep;
        }
        let trimmed = value.trim();
        if trimmed.is_empty() {
            Self::Clear
        } else {
            Self::Set(trimmed.to_string())
        }
    }

    fn normalized(self) -> Self {
        match self {
            Self::Keep => Self::Keep,
            Self::Clear => Self::Clear,
            Self::Set(s) => {
                let t = s.trim();
                if t.is_empty() {
                    Self::Clear
                } else {
                    Self::Set(t.to_string())
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TagEditPatch {
    pub genre: TagFieldEdit,
    pub artist: TagFieldEdit,
    pub title: TagFieldEdit,
    pub album: TagFieldEdit,
    pub bpm: TagFieldEdit,
    pub musical_key: TagFieldEdit,
    pub comment: TagFieldEdit,
}

impl TagEditPatch {
    pub fn is_empty(&self) -> bool {
        matches!(self.genre, TagFieldEdit::Keep)
            && matches!(self.artist, TagFieldEdit::Keep)
            && matches!(self.title, TagFieldEdit::Keep)
            && matches!(self.album, TagFieldEdit::Keep)
            && matches!(self.bpm, TagFieldEdit::Keep)
            && matches!(self.musical_key, TagFieldEdit::Keep)
            && matches!(self.comment, TagFieldEdit::Keep)
    }
}

fn apply_patch_to_tag(tag: &mut Tag, patch: &TagEditPatch) {
    let tag_type = tag.tag_type();

    match patch.genre.clone().normalized() {
        TagFieldEdit::Keep => {}
        TagFieldEdit::Set(v) => tag.set_genre(v),
        TagFieldEdit::Clear => tag.remove_genre(),
    }
    match patch.artist.clone().normalized() {
        TagFieldEdit::Keep => {}
        TagFieldEdit::Set(v) => tag.set_artist(v),
        TagFieldEdit::Clear => tag.remove_artist(),
    }
    match patch.title.clone().normalized() {
        TagFieldEdit::Keep => {}
        TagFieldEdit::Set(v) => tag.set_title(v),
        TagFieldEdit::Clear => tag.remove_title(),
    }
    match patch.album.clone().normalized() {
        TagFieldEdit::Keep => {}
        TagFieldEdit::Set(v) => tag.set_album(v),
        TagFieldEdit::Clear => tag.remove_album(),
    }
    match patch.comment.clone().normalized() {
        TagFieldEdit::Keep => {}
        TagFieldEdit::Set(v) => tag.set_comment(v),
        TagFieldEdit::Clear => tag.remove_comment(),
    }
    match patch.musical_key.clone().normalized() {
        TagFieldEdit::Keep => {}
        TagFieldEdit::Set(v) => {
            tag.insert_text(ItemKey::InitialKey, v);
        }
        TagFieldEdit::Clear => {
            tag.remove_key(&ItemKey::InitialKey);
        }
    }
    match patch.bpm.clone().normalized() {
        TagFieldEdit::Keep => {}
        TagFieldEdit::Set(v) => {
            tag.remove_key(&ItemKey::Bpm);
            tag.remove_key(&ItemKey::IntegerBpm);
            match tag_type {
                TagType::Id3v2 => {
                    tag.insert_text(ItemKey::IntegerBpm, v);
                }
                TagType::Mp4Ilst => {
                    if let Some(parsed) = crate::metadata::parse_bpm_tag(&v) {
                        tag.insert_text(ItemKey::IntegerBpm, (parsed.round() as u32).to_string());
                    }
                    tag.insert_text(ItemKey::Bpm, v);
                }
                _ => {
                    tag.insert_text(ItemKey::Bpm, v);
                }
            }
        }
        TagFieldEdit::Clear => {
            tag.remove_key(&ItemKey::Bpm);
            tag.remove_key(&ItemKey::IntegerBpm);
        }
    }
}

/// Rewrites selected embedded tags in place (MP3, WAV, FLAC, AIFF, M4A) while preserving
/// existing artwork, DJ cue/beatgrid binary frames (`GEOB`/`PRIV`), and untouched metadata.
pub fn rewrite_audio_tags(path: &Path, patch: &TagEditPatch) -> Result<()> {
    if patch.is_empty() {
        return Ok(());
    }

    let mut tagged_file = Probe::open(path)
        .with_context(|| format!("Failed to open {} for tagging", path.display()))?
        .read()
        .with_context(|| format!("Failed to parse tags in {}", path.display()))?;

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    if ext == "wav" {
        if tagged_file.tag(TagType::Id3v2).is_none() {
            tagged_file.insert_tag(Tag::new(TagType::Id3v2));
        }
        if tagged_file.tag(TagType::RiffInfo).is_none() {
            tagged_file.insert_tag(Tag::new(TagType::RiffInfo));
        }
        for tag_type in [TagType::Id3v2, TagType::RiffInfo] {
            if let Some(tag) = tagged_file.tag_mut(tag_type) {
                apply_patch_to_tag(tag, patch);
            }
        }
    } else if let Some(tag) = tagged_file.primary_tag_mut() {
        apply_patch_to_tag(tag, patch);
    } else if let Some(first_tag) = tagged_file.first_tag_mut() {
        apply_patch_to_tag(first_tag, patch);
    } else {
        let tag_type = match ext.as_str() {
            "flac" => TagType::VorbisComments,
            "m4a" => TagType::Mp4Ilst,
            _ => TagType::Id3v2,
        };
        let mut new_tag = Tag::new(tag_type);
        apply_patch_to_tag(&mut new_tag, patch);
        tagged_file.insert_tag(new_tag);
    }

    tagged_file
        .save_to_path(path, WriteOptions::default())
        .with_context(|| format!("Failed to save updated tags to {}", path.display()))?;
    Ok(())
}

/// Rewrites the embedded genre tag while preserving artwork, cues, and all other metadata.
pub fn rewrite_audio_genre_tag(path: &Path, new_genre: &str) -> Result<()> {
    rewrite_audio_tags(
        path,
        &TagEditPatch {
            genre: TagFieldEdit::Set(new_genre.to_string()),
            ..Default::default()
        },
    )
}

/// Applies all `Approved` and `Overridden` Re-genre proposals in Organizer mode (writes tags & moves files).
pub fn apply_approved_regene_proposals(
    db: &CatalogDb,
    output_dir: &Path,
) -> Result<Vec<ReGenreApplyResult>> {
    apply_approved_regene_proposals_with_mode(db, Some(output_dir), true)
}

/// Applies all `Approved` and `Overridden` Re-genre proposals. When `move_files` is true, moves each track
/// into `<output_dir>\MUSIC\<TargetGenre>\`; when `move_files` is false (DJ Tag-Only Mode), writes the
/// genre tag in place and leaves file paths completely untouched.
pub fn apply_approved_regene_proposals_with_mode(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    move_files: bool,
) -> Result<Vec<ReGenreApplyResult>> {
    apply_approved_regene_proposals_with_progress(db, output_dir, move_files, None, |_, _, _| {})
}

/// Applies all `Approved` and `Overridden` Re-genre proposals while streaming progress updates
/// (`completed`, `total`, `current_file_name`) and checking an optional cancellation flag.
pub fn apply_approved_regene_proposals_with_progress<F>(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    move_files: bool,
    cancel: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<Vec<ReGenreApplyResult>>
where
    F: FnMut(u64, u64, &str),
{
    if move_files && output_dir.is_none() {
        return Err(anyhow!("Output folder is not configured"));
    }

    let approved_rows = db.list_regene_proposals(Some("Approved"))?;
    let total = approved_rows.len() as u64;
    if total > 0 {
        on_progress(0, total, "");
    }
    let mut results = Vec::with_capacity(approved_rows.len());

    for (idx, row) in approved_rows.into_iter().enumerate() {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        on_progress(idx as u64, total, &row.file_name);

        let target_raw = match &row.decision {
            ReGenreDecision::Approved => row.proposed_genre.clone(),
            ReGenreDecision::Overridden(custom) => custom.clone(),
            _ => {
                on_progress((idx + 1) as u64, total, &row.file_name);
                continue;
            }
        };
        let target_genre = if move_files {
            sanitize_windows_folder_name(&target_raw)
        } else {
            target_raw.trim().to_string()
        };
        if target_genre.is_empty() {
            results.push(ReGenreApplyResult {
                proposal_id: row.id,
                track_id: row.track_id,
                success: false,
                new_path: None,
                new_genre: target_raw,
                error: Some("Target genre name cannot be empty".to_string()),
            });
            on_progress((idx + 1) as u64, total, &row.file_name);
            continue;
        }

        let src_path = PathBuf::from(&row.file_path);
        if !src_path.exists() {
            results.push(ReGenreApplyResult {
                proposal_id: row.id,
                track_id: row.track_id,
                success: false,
                new_path: None,
                new_genre: target_genre,
                error: Some(format!("File no longer exists: {}", src_path.display())),
            });
            on_progress((idx + 1) as u64, total, &row.file_name);
            continue;
        }

        let step_res = (|| -> Result<PathBuf> {
            rewrite_audio_genre_tag(&src_path, &target_genre)?;
            let new_size = fs::metadata(&src_path)?.len();
            let _ = file_mtime_epoch(&src_path);
            let new_hash = compute_blake3(&src_path)?;

            let dest_path = if move_files {
                let out_dir = output_dir.ok_or_else(|| anyhow!("Output folder is not configured"))?;
                let target_dir = crate::genre::destination_dir_for_genre(out_dir, &target_genre);
                fs::create_dir_all(&target_dir)?;

                if src_path.parent() == Some(target_dir.as_path()) {
                    src_path.clone()
                } else {
                    let candidate = unique_destination_path(&target_dir, &row.file_name, false);
                    safe_move_file(&src_path, &candidate, new_size, Some(&new_hash))?;
                    candidate
                }
            } else {
                src_path.clone()
            };

            db.update_track_after_retag(row.track_id, &dest_path, &target_genre, new_size, &new_hash)?;
            db.set_regene_decision(row.id, &ReGenreDecision::Applied)?;
            let msg = if move_files {
                format!(
                    "Re-genred {} ({} -> {})",
                    row.file_name, row.current_genre, target_genre
                )
            } else {
                format!(
                    "Re-genred {} in place ({} -> {}, file not moved)",
                    row.file_name, row.current_genre, target_genre
                )
            };
            let _ = db.log_activity(
                "info",
                "regene_applied",
                &msg,
                Some(&src_path),
                Some(&dest_path),
                None,
            );
            Ok(dest_path)
        })();

        match step_res {
            Ok(dest_path) => results.push(ReGenreApplyResult {
                proposal_id: row.id,
                track_id: row.track_id,
                success: true,
                new_path: Some(dest_path),
                new_genre: target_genre,
                error: None,
            }),
            Err(err) => {
                let msg = format!("{err}");
                let _ = db.log_activity(
                    "error",
                    "regene_apply_error",
                    &format!("Failed re-genre on {}: {msg}", row.file_name),
                    Some(&src_path),
                    None,
                    None,
                );
                results.push(ReGenreApplyResult {
                    proposal_id: row.id,
                    track_id: row.track_id,
                    success: false,
                    new_path: None,
                    new_genre: target_genre,
                    error: Some(msg),
                });
            }
        }
        on_progress((idx + 1) as u64, total, &row.file_name);
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{NewTrack, TrackStatus};
    use tempfile::tempdir;

    struct StubAnalyzer;

    impl GenreAnalyzer for StubAnalyzer {
        fn model_name(&self) -> &str {
            "StubAnalyzer"
        }

        fn analyze_audio(&self, _audio_path: &Path) -> Result<Vec<GenrePrediction>> {
            Ok(vec![GenrePrediction {
                genre: "Techno".to_string(),
                confidence: 0.92,
            }])
        }
    }

    #[test]
    fn run_regene_analysis_streams_proposal_updates_before_completion() {
        let dir = tempdir().unwrap();
        let db = CatalogDb::open(&dir.path().join("test.db")).unwrap();

        for i in 1..=2 {
            let file_path = dir.path().join(format!("track_{i}.mp3"));
            fs::write(&file_path, b"dummy audio").unwrap();
            db.insert_track(&NewTrack {
                file_path: file_path.to_string_lossy().to_string(),
                original_path: file_path.to_string_lossy().to_string(),
                source_zip: None,
                file_name: format!("track_{i}.mp3"),
                extension: "mp3".to_string(),
                file_size: 11,
                blake3_hash: Some(format!("hash_{i}")),
                genre: "House".to_string(),
                genre_source: "tag".to_string(),
                raw_tag_genre: Some("House".to_string()),
                artist: Some(format!("Artist {i}")),
                title: Some(format!("Track {i}")),
                album: None,
                bpm: Some(130.0),
                duration_secs: Some(180.0),
                comment: None,
                musical_key: None,
                file_mtime: Some(100),
                bitrate_kbps: None,
                sample_rate_hz: None,
                audio_fp: None,
                status: TrackStatus::Sorted,
                duplicate_of_path: None,
                dupe_reason: None,
                batch_id: "b1".to_string(),
            })
            .unwrap();
        }

        let engine = GenreEngine::new(&Default::default());
        let cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let summary = run_regene_analysis(
            &StubAnalyzer,
            &db,
            &engine,
            ReGenreScope::AllLibrary,
            0.30,
            true,
            &cancel,
            |evt| events.push(evt),
        )
        .unwrap();

        assert_eq!(summary.analyzed_count, 2);
        assert_eq!(summary.flagged_count, 2);

        let update_positions: Vec<usize> = events
            .iter()
            .enumerate()
            .filter_map(|(idx, e)| matches!(e, EngineEvent::ReGenreProposalUpdated).then_some(idx))
            .collect();
        let finish_pos = events
            .iter()
            .position(|e| matches!(e, EngineEvent::ReGenreAnalysisFinished(_)))
            .unwrap();

        assert_eq!(update_positions.len(), 2);
        assert!(update_positions.iter().all(|&pos| pos < finish_pos));
    }
}
