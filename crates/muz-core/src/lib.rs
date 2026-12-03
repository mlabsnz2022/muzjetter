pub mod config;
pub mod db;
pub mod dedupe;
pub mod disk;
pub mod events;
pub mod genre;
pub mod metadata;
pub mod organizer;
pub mod regene;
pub mod scanner;
pub mod stability;
pub mod watcher;

pub use config::{AppConfig, DedupeMode};
pub use db::{
    ActivityRecord, CatalogDb, DashboardStats, GenreCount, PendingZipRecord, TrackFilter,
    TrackRecord, TrackStatus, ZipCleanupStatus,
};
pub use disk::{check_disk_status, has_enough_space, DiskHealth, DiskStatus};
pub use events::{EngineCommand, EngineEvent, PassSummary, TaskKind, TaskProgress};
pub use genre::{sanitize_windows_folder_name, GenreEngine};
pub use metadata::{extract_metadata, GenreSource, MetadataHints, TrackMetadata};
pub use organizer::{
    delete_pending_zips, keep_pending_zips, reassign_track_genre, run_processing_pass,
    undo_last_batch, ZipDeleteResult,
};
pub use regene::{GenreAnalyzer, GenrePrediction, ReGenreDecision, ReGenreProposal};
pub use watcher::EngineHandle;
