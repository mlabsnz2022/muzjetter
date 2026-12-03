use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// A ranked genre prediction produced by an audio analyzer (Phase 2: Re-genre).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenrePrediction {
    pub genre: String,
    pub confidence: f32,
}

/// User decision on a Phase 2 Re-genre proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReGenreDecision {
    Pending,
    Approved,
    Overridden(String),
    KeptOriginal,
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

/// Extension trait for Phase 2 ("Re-genre") local audio analysis (e.g. ONNX Discogs-EffNet).
pub trait GenreAnalyzer: Send + Sync {
    fn model_name(&self) -> &str;
    fn analyze_audio(&self, audio_path: &Path) -> Result<Vec<GenrePrediction>>;
}
