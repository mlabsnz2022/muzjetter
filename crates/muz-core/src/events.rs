use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ai_detect::AiScanSummary;
use crate::config::AppConfig;
use crate::db::DbRescanSummary;
use crate::dedupe::DuplicateScanReport;
use crate::disk::DiskStatus;
use crate::history::{HistorySnapshot, UndoEntry};
use crate::organizer::{MergeGenreFolderSummary, TidyFoldersSummary};
use crate::playlist::{
    BatchPlaylistExportOptions, BatchPlaylistExportSummary, PlaylistExportOptions,
    PlaylistExportSummary,
};
use crate::regene::{ReGenreAnalysisSummary, ReGenreDecision, ReGenreScope, TagEditPatch};
use crate::scanner::ZipKind;
use crate::sonic_map::SonicMapBuildSummary;
use crate::updater::{UpdateCheckOutcome, UpdateInfo};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskKind {
    Scanning,
    WaitingForDownloads,
    ExtractingZip,
    VerifyingZip,
    Organizing,
    DownloadingModel,
    AnalyzingAudio,
    RescanningDb,
    DownloadingAiModel,
    DetectingAi,
    ExportingPlaylist,
    TidyingFolders,
    DownloadingUpdate,
    AnalyzingSonicMap,
    MergingGenreFolders,
    ApplyingReGenre,
    ScanningDuplicates,
}

impl TaskKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scanning => "Scanning Watch Folder",
            Self::WaitingForDownloads => "Waiting on Active Downloads",
            Self::ExtractingZip => "Extracting ZIP Archive",
            Self::VerifyingZip => "Verifying Checksums",
            Self::Organizing => "Sorting Audio Files",
            Self::DownloadingModel => "Downloading AI Genre Model",
            Self::AnalyzingAudio => "Analyzing Audio Genres",
            Self::RescanningDb => "Rescanning Library Database",
            Self::DownloadingAiModel => "Downloading AI Detector Model",
            Self::DetectingAi => "Scanning for AI-Generated Audio",
            Self::ExportingPlaylist => "Exporting Playlist Set",
            Self::TidyingFolders => "Tidying Library Folders",
            Self::DownloadingUpdate => "Downloading App Update",
            Self::AnalyzingSonicMap => "Building Sonic Map",
            Self::MergingGenreFolders => "Merging Genre Folders",
            Self::ApplyingReGenre => "Applying Re-genre Changes",
            Self::ScanningDuplicates => "Scanning Library Duplicates",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskProgress {
    pub kind: TaskKind,
    pub completed: u64,
    pub total: u64,
    pub current_item: String,
    pub detail: String,
}

impl TaskProgress {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.completed as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PassSummary {
    pub batch_id: String,
    pub dry_run: bool,
    pub sorted_count: usize,
    pub unknown_count: usize,
    pub dupe_count: usize,
    pub zips_extracted: usize,
    pub sample_packs_extracted: usize,
    pub apps_extracted: usize,
    pub ambiguous_zips_queued: usize,
    pub errored_zips_moved: usize,
    pub skipped_already_scanned: usize,
    pub waiting_on_downloads: usize,
    pub errors: Vec<String>,
}

/// Real-time events emitted by the background engine to the GUI.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    EngineStarted,
    ScanStarted { dry_run: bool },
    TaskUpdated(TaskProgress),
    TaskCleared(TaskKind),
    NewFilesDetected {
        count: usize,
        waiting_names: Vec<String>,
    },
    CountdownTick {
        seconds_remaining: u64,
        auto_scan_enabled: bool,
    },
    DiskStatusUpdated {
        watch_disk: Option<DiskStatus>,
        output_disk: Option<DiskStatus>,
    },
    LowDiskPause {
        drive: String,
        available_gb: f64,
        critical_gb: f64,
    },
    ZipReadyForCleanup {
        zip_path: PathBuf,
        verified_count: usize,
    },
    ScanFinished(PassSummary),
    DatabaseRescanFinished(DbRescanSummary),
    ReGenreModelStatusChanged { installed: bool },
    ReGenreProposalUpdated,
    ReGenreAnalysisFinished(ReGenreAnalysisSummary),
    ReGenreApplyFinished { applied: usize, failed: usize },
    AiDetectorModelStatusChanged { installed: bool },
    AiDetectionFinished(AiScanSummary),
    SonicMapAnalysisFinished(SonicMapBuildSummary),
    PlaylistExportFinished(PlaylistExportSummary),
    BatchPlaylistExportFinished(BatchPlaylistExportSummary),
    TidyFoldersFinished(TidyFoldersSummary),
    GenreFolderMerged(MergeGenreFolderSummary),
    EmptyGenreFoldersCleaned { removed_count: usize },
    TagEditFinished {
        updated: usize,
        failed: usize,
        in_place: bool,
    },
    AllModelsDownloadFinished {
        regene_installed: bool,
        ai_installed: bool,
        error: Option<String>,
    },
    UpdateCheckFinished {
        manual: bool,
        outcome: Result<UpdateCheckOutcome, String>,
    },
    UpdateInstalledRestartRequired {
        exe_path: PathBuf,
        version: String,
    },
    UpdateInstallFailed(String),
    CatalogChanged,
    DuplicateScanFinished(DuplicateScanReport),
    DuplicateResolved(String),
    HistoryChanged(HistorySnapshot),
    HistoryActionFinished {
        is_redo: bool,
        label: String,
        applied: usize,
        failed: usize,
    },
    Error(String),
}

/// Commands sent from the GUI to the background engine actor.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    ScanNow { dry_run_override: Option<bool> },
    RescanDatabase,
    CancelCurrentPass,
    CancelTask(TaskKind),
    UpdateConfig(AppConfig),
    SwitchLibrary {
        new_config: AppConfig,
        db_path: PathBuf,
        reset_db: bool,
        rescan_after: bool,
    },
    RefreshDiskStatus,
    DeletePendingZips { ids: Vec<i64>, permanent: bool },
    KeepPendingZips { ids: Vec<i64> },
    ResolveAmbiguousZip { id: i64, chosen_kind: ZipKind },
    DismissAmbiguousZip { id: i64 },
    DeleteTracks { ids: Vec<i64>, permanent: bool },
    ReassignTrackGenre { track_id: i64, new_genre: String },
    ReassignTracksGenre { track_ids: Vec<i64>, new_genre: String },
    InstantReGenreAssign { track_ids: Vec<i64>, new_genre: String },
    MergeGenreFolder {
        source_genre: String,
        target_genre: String,
        write_tags: bool,
    },
    CleanupEmptyGenreFolders,
    UndoLastBatch,
    ClearScanHistory { watch_dir: PathBuf },
    DownloadReGenreModel,
    RunReGenreAnalysis {
        scope: ReGenreScope,
        min_confidence: f32,
        force_reanalyze: bool,
    },
    SetReGenreDecision {
        proposal_id: i64,
        decision: ReGenreDecision,
    },
    BulkSetReGenreDecision {
        min_confidence: Option<f32>,
        decision: ReGenreDecision,
    },
    ApplyApprovedReGenre,
    DownloadAiDetectorModel,
    RunAiDetection {
        scope: ReGenreScope,
        force_rescan: bool,
    },
    RunSonicMapAnalysis {
        force_reanalyze: bool,
        use_neural_fusion: bool,
    },
    MoveTracksToAiFolder {
        track_ids: Vec<i64>,
    },
    MoveTracksToLoops {
        track_ids: Vec<i64>,
    },
    ScanLibraryDuplicates {
        compute_audio_fps: bool,
    },
    SwapDuplicateTrack {
        keep_track_id: i64,
        replace_track_id: i64,
        trash_replaced: bool,
    },
    MoveTrackToDupes {
        dupe_track_id: i64,
        original_track_id: i64,
        reason: String,
    },
    IgnoreDuplicatePair {
        track_id_a: i64,
        track_id_b: i64,
    },
    IgnoreDuplicateGroup {
        track_ids: Vec<i64>,
    },
    ClearIgnoredDuplicatePairs,
    EditTracksTags {
        track_ids: Vec<i64>,
        patch: TagEditPatch,
    },
    TagTracksAsAi {
        track_ids: Vec<i64>,
    },
    IgnoreAiDetections {
        track_ids: Vec<i64>,
    },
    ExportPlaylist(PlaylistExportOptions),
    ExportPlaylistsBatch(BatchPlaylistExportOptions),
    ClearActivityLog,
    UndoSteps(usize),
    RedoSteps(usize),
    RecordUndoEntry(UndoEntry),
    ClearHistory,
    TidyOutputFolders,
    DownloadAllModels,
    CheckForUpdates { manual: bool },
    InstallUpdate(UpdateInfo),
    Shutdown,
}
