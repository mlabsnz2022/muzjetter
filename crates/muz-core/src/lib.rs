pub mod ai_detect;
pub mod audio_dsp;
pub mod config;
pub mod db;
pub mod dedupe;
pub mod disk;
pub mod events;
pub mod genre;
pub mod history;
pub mod metadata;
pub mod organizer;
pub mod playlist;
pub mod regene;
pub mod safety;
pub mod scanner;
pub mod sonic_map;
pub mod stability;
pub mod updater;
pub mod watcher;

pub use ai_detect::{
    ai_detector_model_path, download_ai_detector_model, inspect_ai_tag_hint,
    inspect_ai_tag_hint_from_text, is_ai_detector_model_installed, move_tracks_to_ai_folder,
    run_ai_detection_scan, tag_tracks_as_ai_in_place, AiAudioAnalyzer, AiScanSummary,
    AiTrackAnalysis, AiVerdict, FakeprintOnnxAnalyzer, LIKELY_AI_THRESHOLD, UNCERTAIN_THRESHOLD,
};
pub use config::{
    default_genre_families, default_library_visible_columns, normalize_genre_key,
    AmbiguousZipPolicy, AppConfig, AppTheme, ButtonAccentPreset, DedupeMode,
    DuplicateGenreImportPolicy, GenreFamilyRule, LibraryColumn, LibraryMode, LibraryProfile,
    OutputSwitchBehavior, CURRENT_DISCLAIMER_VERSION, CURRENT_TOUR_VERSION,
    EXTRA_METADATA_COLUMNS,
};
pub use db::{
    file_mtime_epoch, normalize_db_path, ActivityRecord, AiDetectionCounts, AiDetectionRow,
    AmbiguousZipRecord, CatalogDb, DashboardStats, DbRescanSummary, GenreCount, PendingZipRecord,
    PlaylistSnapshot, PlaylistSummary, ReGenreCounts, ReGenreProposalRow, TrackFilter, TrackRecord,
    TrackStatus, ZipCleanupStatus,
};
pub use dedupe::{
    audio_fingerprint_similarity, audio_quality_rank, compute_audio_fingerprint,
    move_track_to_dupes, scan_library_duplicates, swap_duplicate_track, sync_in_place_library,
    DuplicateGroup, DuplicateMatchKind, DuplicateMember, DuplicateScanReport,
};
pub use disk::{check_disk_status, has_enough_space, DiskHealth, DiskStatus};
pub use events::{EngineCommand, EngineEvent, PassSummary, TaskKind, TaskProgress};
pub use genre::{
    classify_genre_similarity, count_files_in_dir, count_legacy_root_genre_folders,
    destination_dir_for_genre, find_similar_genre_pairs, find_similar_genres_for, genre_pair_key,
    is_utility_bucket_name, match_existing_genre_on_import, resolve_existing_genre_dir,
    sanitize_windows_filename, sanitize_windows_folder_name, GenreEngine, GenreSimilarityKind,
    ImportGenreMatch, SimilarGenrePair, MUSIC_ROOT_FOLDER, UTILITY_BUCKETS,
};
pub use history::{
    apply_undo_entry, AiDetectionSnapshot, DeletedTrackSnapshot, HistoryItemSummary,
    HistorySnapshot, ProposalSnapshot, TagRestoreScope, UndoEntry, UndoOp, UndoRedoStack,
    MAX_UNDO_HISTORY,
};
pub use metadata::{
    extract_bpm_from_filename, extract_metadata, parse_bpm_tag, GenreSource, MetadataHints,
    TrackMetadata,
};
pub use organizer::{
    cleanup_empty_genre_folders, delete_pending_zips, delete_tracks, dismiss_ambiguous_zip,
    edit_tracks_tags, keep_pending_zips, merge_genre_folder, merge_genre_folder_with_progress,
    reassign_track_genre, reassign_track_genre_with_mode, reassign_track_genre_with_options,
    reassign_tracks_genre, reassign_tracks_genre_with_mode, remove_empty_genre_dir_if_safe,
    rescan_library_database, rescan_library_database_with_mode, resolve_ambiguous_zip,
    run_processing_pass, tidy_output_folders_into_music, undo_last_batch, MergeGenreFolderSummary,
    TidyFoldersSummary, TrackDeleteResult, TrackReassignResult, TrackTagEditResult,
    ZipDeleteResult,
};
pub use playlist::{
    export_playlist, export_playlists_batch, format_numbered_export_filename,
    BatchPlaylistExportItem, BatchPlaylistExportOptions, BatchPlaylistExportSummary,
    PlaylistExportMode, PlaylistExportOptions, PlaylistExportSummary,
};
pub use regene::{
    apply_approved_regene_proposals, apply_approved_regene_proposals_with_mode,
    apply_approved_regene_proposals_with_progress, download_effnet_model, is_model_installed,
    map_discogs_label, model_paths, rewrite_audio_genre_tag, rewrite_audio_tags,
    run_regene_analysis, DiscogsEffNetAnalyzer, GenreAnalyzer, GenrePrediction,
    ReGenreAnalysisSummary, ReGenreApplyResult, ReGenreDecision, ReGenreProposal, ReGenreScope,
    TagEditPatch, TagFieldEdit,
};
pub use safety::{
    inspect_watch_folder_safety, is_watch_dir_acknowledged, RiskLevel, SafetyFinding,
    WatchFolderSafetyReport,
};
pub use scanner::ZipKind;
pub use sonic_map::{
    camelot_compatibility, compute_galaxy_layout, extract_sonic_features_from_file,
    extract_sonic_features_from_samples, feature_vector, find_sonic_neighbors, format_camelot,
    parse_camelot_key, run_sonic_map_build, sonic_similarity, CamelotKey, KeyMatchLevel,
    SonicFeatures, SonicMapBuildSummary, SonicMapPoint, SONIC_ANALYZER_VERSION,
};
pub use updater::{
    check_latest_release, cleanup_old_update_artifacts, download_and_install_update,
    UpdateCheckOutcome, UpdateInfo, CURRENT_APP_VERSION, GITHUB_RELEASES_PAGE_URL,
};
pub use watcher::EngineHandle;
