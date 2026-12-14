use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zip::ZipArchive;

use crate::config::{AmbiguousZipPolicy, AppConfig, LibraryMode};
use crate::db::{
    file_mtime_epoch, normalize_db_path, normalize_zip_entry_key, CatalogDb, DbRescanSummary,
    NewTrack, TrackFilter, TrackStatus, ZipCleanupStatus,
};
use crate::dedupe::{
    check_duplicate_with_options, compute_blake3, extract_mix_from_name_or_title,
    sync_existing_output_library, sync_in_place_library, unique_destination_path, BatchIndex,
    DuplicateCheckResult,
};
use crate::disk::{check_disk_status, has_enough_space, DiskHealth};
use crate::events::{EngineEvent, PassSummary, TaskKind, TaskProgress};
use crate::genre::{
    destination_dir_for_genre, is_utility_bucket_name, match_existing_genre_on_import,
    sanitize_windows_filename, sanitize_windows_folder_name, GenreEngine, GenreSimilarityKind,
    ImportGenreMatch, MUSIC_ROOT_FOLDER,
};
use crate::metadata::{extract_metadata, GenreSource, MetadataHints, TrackMetadata};
use crate::regene::{rewrite_audio_genre_tag, rewrite_audio_tags, TagEditPatch, TagFieldEdit};
use crate::scanner::{
    inspect_zip_archive, scan_watch_directory, AudioFormat, DiscoveredItem, ZipAudioEntry,
    ZipGenericEntry, ZipKind,
};
use crate::stability::{FileStability, StabilityTracker};

#[derive(Debug, Clone)]
pub struct ZipDeleteResult {
    pub id: i64,
    pub zip_path: String,
    pub success: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TrackDeleteResult {
    pub id: i64,
    pub file_path: String,
    pub success: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TrackReassignResult {
    pub id: i64,
    pub success: bool,
    pub new_path: Option<PathBuf>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TrackTagEditResult {
    pub id: i64,
    pub success: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TidyFoldersSummary {
    pub folders_moved: usize,
    pub files_moved: usize,
    pub db_rows_updated: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MergeGenreFolderSummary {
    pub source_genre: String,
    pub target_genre: String,
    pub tracks_moved: usize,
    pub tracks_failed: usize,
    pub empty_folder_removed: bool,
}

fn collect_known_genres(db: &CatalogDb) -> Vec<String> {
    let mut seen_lower = HashSet::new();
    let mut out = Vec::new();
    if let Ok(counts) = db.genre_counts_filtered(false) {
        for g in counts {
            let trimmed = g.genre.trim();
            if !trimmed.is_empty()
                && !is_utility_bucket_name(trimmed)
                && seen_lower.insert(trimmed.to_lowercase())
            {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

fn resolve_import_folder_name(
    raw_genre: &str,
    known_genres: &mut Vec<String>,
    config: &AppConfig,
    db: &CatalogDb,
    batch_id: &str,
    dry_run: bool,
) -> String {
    match match_existing_genre_on_import(
        raw_genre,
        known_genres,
        config.duplicate_genre_import_policy,
        &config.ignored_similar_genre_pairs,
    ) {
        ImportGenreMatch::Exact(existing) => existing,
        ImportGenreMatch::AutoMergedTwin { target } => {
            let prefix = if dry_run { "[DRY RUN] " } else { "" };
            let _ = db.log_activity(
                "info",
                "genre_auto_merged",
                &format!(
                    "{prefix}Auto-merged punctuation twin genre \"{raw_genre}\" -> existing \"{target}\""
                ),
                None,
                None,
                Some(batch_id),
            );
            target
        }
        ImportGenreMatch::KeepIncoming { similar_existing } => {
            if let Some((sim, kind)) = similar_existing {
                let kind_lbl = match kind {
                    GenreSimilarityKind::PunctuationTwin => "Twin",
                    GenreSimilarityKind::FuzzyMatch => "Similar",
                };
                let prefix = if dry_run { "[DRY RUN] " } else { "" };
                let _ = db.log_activity(
                    "warn",
                    "genre_similar_detected",
                    &format!(
                        "{prefix}Imported \"{raw_genre}\" ({kind_lbl} to existing \"{sim}\" - review in Dashboard -> Similar Genres)"
                    ),
                    None,
                    None,
                    Some(batch_id),
                );
            }
            if !dry_run && !known_genres.iter().any(|g| g.eq_ignore_ascii_case(raw_genre)) {
                known_genres.push(raw_genre.to_string());
            }
            raw_genre.to_string()
        }
    }
}

/// Runs one full scan-and-organize pass on `config.watch_dir` -> `config.output_dir`.
pub fn run_processing_pass<F>(
    config: &AppConfig,
    db: &CatalogDb,
    stability: &mut StabilityTracker,
    cancel_flag: &AtomicBool,
    dry_run_override: Option<bool>,
    mut emit: F,
) -> Result<PassSummary>
where
    F: FnMut(EngineEvent),
{
    if config.is_in_place_mode() {
        return Err(anyhow!(
            "Downloads Organizer pass is disabled while in DJ Tag-Only Mode"
        ));
    }

    let watch_dir = config
        .watch_dir
        .as_ref()
        .ok_or_else(|| anyhow!("Watch folder is not configured"))?;
    let output_dir = config
        .output_dir
        .as_ref()
        .ok_or_else(|| anyhow!("Output folder is not configured"))?;

    if !watch_dir.exists() {
        return Err(anyhow!(
            "Watch folder does not exist: {}",
            watch_dir.display()
        ));
    }

    let dry_run = dry_run_override.unwrap_or(config.dry_run);
    let batch_id = Uuid::new_v4().to_string();
    let mut summary = PassSummary {
        batch_id: batch_id.clone(),
        dry_run,
        ..Default::default()
    };

    emit(EngineEvent::ScanStarted { dry_run });

    // Pre-flight disk check on output drive
    if !dry_run {
        fs::create_dir_all(output_dir).with_context(|| {
            format!("Failed to create output folder {}", output_dir.display())
        })?;
        if let Some(disk) = check_disk_status(
            output_dir,
            config.low_disk_warn_gb,
            config.low_disk_critical_gb,
        ) {
            if disk.health == DiskHealth::Critical {
                emit(EngineEvent::LowDiskPause {
                    drive: disk.mount_point.clone(),
                    available_gb: disk.available_gb,
                    critical_gb: config.low_disk_critical_gb,
                });
                let _ = db.log_activity(
                    "error",
                    "low_disk_pause",
                    &format!(
                        "Processing paused: drive {} has only {:.2} GB free (threshold {:.2} GB)",
                        disk.mount_point, disk.available_gb, config.low_disk_critical_gb
                    ),
                    None,
                    Some(output_dir),
                    Some(&batch_id),
                );
                summary.errors.push(format!(
                    "Low disk space on {}: {:.2} GB free",
                    disk.mount_point, disk.available_gb
                ));
                emit(EngineEvent::ScanFinished(summary.clone()));
                return Ok(summary);
            }
        }
    }

    let genre_engine = GenreEngine::new(&config.genre_aliases);

    emit(EngineEvent::TaskUpdated(TaskProgress {
        kind: TaskKind::Scanning,
        completed: 0,
        total: 0,
        current_item: watch_dir.display().to_string(),
        detail: if config.pack_and_app_mode {
            "Scanning ZIP archives (Packs & Apps mode)…".to_string()
        } else {
            "Indexing output library & scanning watch folder…".to_string()
        },
    }));

    if !dry_run && !config.pack_and_app_mode {
        if let Err(err) = sync_existing_output_library(output_dir, &genre_engine, db) {
            summary
                .errors
                .push(format!("Output library sync warning: {err}"));
        }
    }

    let scan_out = scan_watch_directory(
        watch_dir,
        Some(output_dir),
        Some(db),
        !dry_run,
        config.pack_and_app_mode,
        config.ambiguous_zip_policy,
        &config.custom_sample_pack_keywords,
    );
    summary.skipped_already_scanned = scan_out.skipped_already_scanned;
    summary.errors.extend(scan_out.errors);

    // Filter through stability gate
    let mut ready_items = Vec::new();
    let mut waiting_names = Vec::new();

    for item in scan_out.items {
        if cancel_flag.load(Ordering::Relaxed) {
            break;
        }
        match stability.check_path(item.path(), config.stability_delay_secs) {
            FileStability::Ready => ready_items.push(item),
            FileStability::StillDownloading => {
                if let Some(name) = item.path().file_name().and_then(|n| n.to_str()) {
                    waiting_names.push(name.to_string());
                }
            }
            FileStability::NotFound => {}
        }
    }
    stability.prune_missing();
    summary.waiting_on_downloads = waiting_names.len();

    emit(EngineEvent::NewFilesDetected {
        count: ready_items.len() + waiting_names.len(),
        waiting_names: waiting_names.clone(),
    });

    if !waiting_names.is_empty() {
        emit(EngineEvent::TaskUpdated(TaskProgress {
            kind: TaskKind::WaitingForDownloads,
            completed: 0,
            total: waiting_names.len() as u64,
            current_item: waiting_names.first().cloned().unwrap_or_default(),
            detail: format!("{} file(s) still downloading or locked", waiting_names.len()),
        }));
    } else {
        emit(EngineEvent::TaskCleared(TaskKind::WaitingForDownloads));
    }

    emit(EngineEvent::TaskCleared(TaskKind::Scanning));

    if ready_items.is_empty() {
        emit(EngineEvent::ScanFinished(summary.clone()));
        return Ok(summary);
    }

    let total_units: u64 = ready_items
        .iter()
        .map(|it| match it {
            DiscoveredItem::LooseAudio { .. } | DiscoveredItem::UnreadableZip { .. } => 1,
            DiscoveredItem::ZipArchive {
                kind: ZipKind::MusicTracks,
                audio_entries,
                ..
            } => audio_entries.len() as u64,
            DiscoveredItem::ZipArchive {
                kind: ZipKind::Ambiguous,
                ..
            } => 0,
            DiscoveredItem::ZipArchive { all_entries, .. } => all_entries.len() as u64,
        })
        .sum();

    let mut completed_units = 0u64;
    let mut batch_index = BatchIndex::default();
    let mut known_genres = collect_known_genres(db);

    for item in ready_items {
        if cancel_flag.load(Ordering::Relaxed) {
            summary.errors.push("Pass cancelled by user".to_string());
            break;
        }

        match item {
            DiscoveredItem::LooseAudio {
                path,
                format,
                size,
                mtime_epoch,
            } => {
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("track")
                    .to_string();

                emit(EngineEvent::TaskUpdated(TaskProgress {
                    kind: TaskKind::Organizing,
                    completed: completed_units,
                    total: total_units,
                    current_item: file_name.clone(),
                    detail: if dry_run {
                        "Previewing genre & destination (Dry Run)".to_string()
                    } else if config.copy_instead_of_move {
                        "Inspecting tags & copying to genre folder (Copy Mode)".to_string()
                    } else {
                        "Inspecting tags & moving to genre folder".to_string()
                    },
                }));

                match process_loose_audio(
                    &path,
                    format,
                    size,
                    output_dir,
                    config,
                    &genre_engine,
                    db,
                    &mut batch_index,
                    &mut known_genres,
                    &batch_id,
                    dry_run,
                ) {
                    Ok(outcome) => {
                        match outcome {
                            TrackStatus::Sorted => summary.sorted_count += 1,
                            TrackStatus::Unknown => summary.unknown_count += 1,
                            TrackStatus::Dupe => summary.dupe_count += 1,
                        }
                        if !dry_run {
                            let _ = db.record_scanned_source_file(
                                watch_dir,
                                &path,
                                "loose_audio",
                                size,
                                mtime_epoch,
                                "processed",
                                None,
                            );
                            stability.forget(&path);
                        }
                    }
                    Err(err) => {
                        let msg = format!("Failed processing {}: {err}", path.display());
                        summary.errors.push(msg.clone());
                        let _ = db.log_activity(
                            "error",
                            "process_error",
                            &msg,
                            Some(&path),
                            None,
                            Some(&batch_id),
                        );
                    }
                }
                completed_units += 1;
            }

            DiscoveredItem::UnreadableZip {
                path,
                size,
                mtime_epoch,
                error,
            } => {
                let zip_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("broken.zip")
                    .to_string();
                emit(EngineEvent::TaskUpdated(TaskProgress {
                    kind: TaskKind::Organizing,
                    completed: completed_units,
                    total: total_units,
                    current_item: zip_name.clone(),
                    detail: if dry_run {
                        "Previewing unreadable ZIP quarantine (Dry Run)".to_string()
                    } else {
                        "Moving unreadable ZIP to ERRORED".to_string()
                    },
                }));

                if dry_run {
                    let msg = format!("[DRY RUN] Unreadable ZIP {zip_name} -> ERRORED\\ ({error})");
                    let _ = db.log_activity(
                        "warn",
                        "dry_run_errored_zip",
                        &msg,
                        Some(&path),
                        Some(&output_dir.join("ERRORED")),
                        Some(&batch_id),
                    );
                    summary.errors.push(msg);
                } else {
                    match quarantine_errored_zip(&path, output_dir, db, &error, &batch_id) {
                        Ok(_) => {
                            summary.errored_zips_moved += 1;
                            stability.forget(&path);
                        }
                        Err(move_err) => {
                            let msg = format!(
                                "Unreadable ZIP ({error}); also failed moving {} to ERRORED: {move_err}",
                                path.display()
                            );
                            summary.errors.push(msg.clone());
                            let _ = db.record_scanned_source_file(
                                watch_dir,
                                &path,
                                "zip_archive",
                                size,
                                mtime_epoch,
                                "partial_error",
                                Some(&msg),
                            );
                            let _ = db.log_activity(
                                "error",
                                "zip_error",
                                &msg,
                                Some(&path),
                                None,
                                Some(&batch_id),
                            );
                        }
                    }
                }
                completed_units += 1;
            }

            DiscoveredItem::ZipArchive {
                path,
                size,
                mtime_epoch,
                kind,
                audio_entries,
                all_entries,
                non_audio_names,
                total_uncompressed_bytes,
                classification_reason,
                avg_audio_duration_secs,
                unreadable_entries,
            } => {
                let zip_display = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("archive.zip")
                    .to_string();
                let unit_count = match kind {
                    ZipKind::MusicTracks => audio_entries.len() as u64,
                    ZipKind::SamplePack | ZipKind::AppPackage => all_entries.len() as u64,
                    ZipKind::Ambiguous => 0,
                };

                if kind == ZipKind::Ambiguous {
                    if dry_run {
                        let _ = db.log_activity(
                            "info",
                            "dry_run_ambiguous_zip",
                            &format!(
                                "[DRY RUN] Ambiguous ZIP awaiting classification: {} ({})",
                                zip_display, classification_reason
                            ),
                            Some(&path),
                            None,
                            Some(&batch_id),
                        );
                    } else {
                        let _ = db.upsert_ambiguous_zip(
                            &path,
                            size,
                            mtime_epoch,
                            audio_entries.len(),
                            all_entries.len(),
                            avg_audio_duration_secs,
                            &classification_reason,
                        );
                        let _ = db.record_scanned_source_file(
                            watch_dir,
                            &path,
                            "ambiguous_zip",
                            size,
                            mtime_epoch,
                            "ambiguous_review",
                            Some(&classification_reason),
                        );
                        let _ = db.log_activity(
                            "warn",
                            "zip_ambiguous",
                            &format!(
                                "Queued ambiguous ZIP for user review: {} ({})",
                                zip_display, classification_reason
                            ),
                            Some(&path),
                            None,
                            Some(&batch_id),
                        );
                        stability.forget(&path);
                        summary.ambiguous_zips_queued += 1;
                    }
                    continue;
                }

                if !dry_run
                    && !has_enough_space(
                        output_dir,
                        total_uncompressed_bytes,
                        config.low_disk_critical_gb,
                    )
                {
                    let msg = format!(
                        "Skipped ZIP {}: insufficient disk space (needs {:.1} MB + reserve)",
                        zip_display,
                        total_uncompressed_bytes as f64 / (1024.0 * 1024.0)
                    );
                    summary.errors.push(msg.clone());
                    let _ = db.log_activity(
                        "warn",
                        "zip_skipped_disk",
                        &msg,
                        Some(&path),
                        Some(output_dir),
                        Some(&batch_id),
                    );
                    completed_units += unit_count;
                    continue;
                }

                match kind {
                    ZipKind::MusicTracks => {
                        match process_zip_archive(
                            watch_dir,
                            &path,
                            size,
                            mtime_epoch,
                            &audio_entries,
                            &non_audio_names,
                            output_dir,
                            config,
                            &genre_engine,
                            db,
                            &mut batch_index,
                            &mut known_genres,
                            &batch_id,
                            dry_run,
                            cancel_flag,
                            &mut completed_units,
                            total_units,
                            &mut emit,
                        ) {
                            Ok(zip_res) => {
                                summary.sorted_count += zip_res.sorted;
                                summary.unknown_count += zip_res.unknown;
                                summary.dupe_count += zip_res.dupes;
                                let total_failed = zip_res.failed_entries + unreadable_entries;
                                if total_failed > 0 && !dry_run && !cancel_flag.load(Ordering::Relaxed) {
                                    let reason = format!(
                                        "Salvaged {}/{} audio file(s); {} broken entry(ies)",
                                        zip_res.verified_count,
                                        audio_entries.len(),
                                        total_failed
                                    );
                                    summary.errors.push(format!("{zip_display}: {reason}"));
                                    if quarantine_errored_zip(
                                        &path,
                                        output_dir,
                                        db,
                                        &reason,
                                        &batch_id,
                                    )
                                    .is_ok()
                                    {
                                        summary.errored_zips_moved += 1;
                                        stability.forget(&path);
                                    }
                                } else if zip_res.verified_all && !dry_run {
                                    summary.zips_extracted += 1;
                                    stability.forget(&path);
                                    emit(EngineEvent::ZipReadyForCleanup {
                                        zip_path: path.clone(),
                                        verified_count: zip_res.verified_count,
                                    });
                                }
                            }
                            Err(err) => {
                                let msg = format!("ZIP processing error ({}): {err}", path.display());
                                summary.errors.push(msg.clone());
                                if !dry_run && !cancel_flag.load(Ordering::Relaxed) {
                                    if quarantine_errored_zip(
                                        &path,
                                        output_dir,
                                        db,
                                        &err.to_string(),
                                        &batch_id,
                                    )
                                    .is_ok()
                                    {
                                        summary.errored_zips_moved += 1;
                                        stability.forget(&path);
                                    } else {
                                        let _ = db.record_scanned_source_file(
                                            watch_dir,
                                            &path,
                                            "zip_archive",
                                            size,
                                            mtime_epoch,
                                            "partial_error",
                                            Some(&msg),
                                        );
                                        let _ = db.log_activity(
                                            "error",
                                            "zip_error",
                                            &msg,
                                            Some(&path),
                                            None,
                                            Some(&batch_id),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    ZipKind::SamplePack | ZipKind::AppPackage => {
                        match process_bundle_zip_archive(
                            watch_dir,
                            &path,
                            size,
                            mtime_epoch,
                            kind,
                            &all_entries,
                            output_dir,
                            db,
                            &batch_id,
                            dry_run,
                            cancel_flag,
                            &mut completed_units,
                            total_units,
                            &mut emit,
                        ) {
                            Ok(bundle_stats) => {
                                let total_failed = bundle_stats.failed_entries + unreadable_entries;
                                if !dry_run && total_failed > 0 && !cancel_flag.load(Ordering::Relaxed) {
                                    let reason = format!(
                                        "Salvaged {}/{} file(s); {} broken entry(ies)",
                                        bundle_stats.verified_count,
                                        all_entries.len(),
                                        total_failed
                                    );
                                    summary.errors.push(format!("{zip_display}: {reason}"));
                                    if quarantine_errored_zip(
                                        &path,
                                        output_dir,
                                        db,
                                        &reason,
                                        &batch_id,
                                    )
                                    .is_ok()
                                    {
                                        summary.errored_zips_moved += 1;
                                        stability.forget(&path);
                                    }
                                } else if !dry_run && bundle_stats.verified_count == all_entries.len() {
                                    summary.zips_extracted += 1;
                                    match kind {
                                        ZipKind::SamplePack => summary.sample_packs_extracted += 1,
                                        ZipKind::AppPackage => summary.apps_extracted += 1,
                                        ZipKind::MusicTracks | ZipKind::Ambiguous => {}
                                    }
                                    stability.forget(&path);
                                    emit(EngineEvent::ZipReadyForCleanup {
                                        zip_path: path.clone(),
                                        verified_count: bundle_stats.verified_count,
                                    });
                                }
                            }
                            Err(err) => {
                                let msg = format!(
                                    "{} extraction error ({}): {err}",
                                    if kind == ZipKind::SamplePack {
                                        "Sample pack"
                                    } else {
                                        "App package"
                                    },
                                    path.display()
                                );
                                summary.errors.push(msg.clone());
                                if !dry_run && !cancel_flag.load(Ordering::Relaxed) {
                                    if quarantine_errored_zip(
                                        &path,
                                        output_dir,
                                        db,
                                        &err.to_string(),
                                        &batch_id,
                                    )
                                    .is_ok()
                                    {
                                        summary.errored_zips_moved += 1;
                                        stability.forget(&path);
                                    } else {
                                        let _ = db.record_scanned_source_file(
                                            watch_dir,
                                            &path,
                                            if kind == ZipKind::SamplePack {
                                                "sample_pack_zip"
                                            } else {
                                                "app_zip"
                                            },
                                            size,
                                            mtime_epoch,
                                            "partial_error",
                                            Some(&msg),
                                        );
                                        let _ = db.log_activity(
                                            "error",
                                            "zip_error",
                                            &msg,
                                            Some(&path),
                                            None,
                                            Some(&batch_id),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    ZipKind::Ambiguous => {}
                }
            }
        }
    }

    emit(EngineEvent::TaskCleared(TaskKind::ExtractingZip));
    emit(EngineEvent::TaskCleared(TaskKind::VerifyingZip));
    emit(EngineEvent::TaskCleared(TaskKind::Organizing));

    if !dry_run {
        emit(EngineEvent::CatalogChanged);
    }
    emit(EngineEvent::ScanFinished(summary.clone()));
    Ok(summary)
}

/// Resolves an ambiguous ZIP queued for manual user classification by extracting it under the chosen `ZipKind`.
pub fn resolve_ambiguous_zip<F>(
    id: i64,
    chosen_kind: ZipKind,
    config: &AppConfig,
    db: &CatalogDb,
    cancel_flag: &AtomicBool,
    mut emit: F,
) -> Result<()>
where
    F: FnMut(EngineEvent),
{
    if chosen_kind == ZipKind::Ambiguous {
        return Err(anyhow!("Must choose MusicTracks, SamplePack, or AppPackage"));
    }
    let output_dir = config
        .output_dir
        .as_ref()
        .ok_or_else(|| anyhow!("Output folder is not configured"))?;
    let record = db
        .get_ambiguous_zip_by_id(id)?
        .ok_or_else(|| anyhow!("Ambiguous ZIP record #{id} not found"))?;
    let zip_path = PathBuf::from(&record.zip_path);
    if !zip_path.is_file() {
        db.delete_ambiguous_zip(id)?;
        return Err(anyhow!("ZIP file no longer exists: {}", zip_path.display()));
    }

    let meta = fs::metadata(&zip_path)?;
    let size = meta.len();
    let mtime_epoch = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(record.zip_mtime);

    let Some(DiscoveredItem::ZipArchive {
        audio_entries,
        all_entries,
        non_audio_names,
        total_uncompressed_bytes,
        ..
    }) = inspect_zip_archive(
        &zip_path,
        size,
        mtime_epoch,
        false,
        AmbiguousZipPolicy::AutoBestGuess,
        &[],
    )?
    else {
        return Err(anyhow!("Archive contains no extractable files"));
    };

    if !has_enough_space(output_dir, total_uncompressed_bytes, config.low_disk_critical_gb) {
        return Err(anyhow!("Insufficient disk space on output drive"));
    }

    let watch_root = config
        .watch_dir
        .as_deref()
        .unwrap_or_else(|| zip_path.parent().unwrap_or(output_dir));
    let batch_id = Uuid::new_v4().to_string();
    let genre_engine = GenreEngine::new(&config.genre_aliases);
    let mut batch_index = BatchIndex::default();
    let mut known_genres = collect_known_genres(db);

    let res: Result<()> = match chosen_kind {
        ZipKind::MusicTracks => {
            if audio_entries.is_empty() {
                return Err(anyhow!("No MP3/WAV files found inside archive"));
            }
            let total_units = audio_entries.len() as u64;
            let mut completed = 0u64;
            let zip_res = process_zip_archive(
                watch_root,
                &zip_path,
                size,
                mtime_epoch,
                &audio_entries,
                &non_audio_names,
                output_dir,
                config,
                &genre_engine,
                db,
                &mut batch_index,
                &mut known_genres,
                &batch_id,
                false,
                cancel_flag,
                &mut completed,
                total_units,
                &mut emit,
            )?;
            if zip_res.verified_all {
                emit(EngineEvent::ZipReadyForCleanup {
                    zip_path: zip_path.clone(),
                    verified_count: zip_res.verified_count,
                });
            }
            Ok(())
        }
        ZipKind::SamplePack | ZipKind::AppPackage => {
            let total_units = all_entries.len() as u64;
            let mut completed = 0u64;
            let bundle_stats = process_bundle_zip_archive(
                watch_root,
                &zip_path,
                size,
                mtime_epoch,
                chosen_kind,
                &all_entries,
                output_dir,
                db,
                &batch_id,
                false,
                cancel_flag,
                &mut completed,
                total_units,
                &mut emit,
            )?;
            if bundle_stats.failed_entries == 0 && bundle_stats.verified_count == all_entries.len() {
                emit(EngineEvent::ZipReadyForCleanup {
                    zip_path: zip_path.clone(),
                    verified_count: bundle_stats.verified_count,
                });
            }
            Ok(())
        }
        ZipKind::Ambiguous => unreachable!(),
    };

    emit(EngineEvent::TaskCleared(TaskKind::ExtractingZip));
    emit(EngineEvent::TaskCleared(TaskKind::VerifyingZip));
    emit(EngineEvent::TaskCleared(TaskKind::Organizing));

    res?;
    db.delete_ambiguous_zip(id)?;
    emit(EngineEvent::CatalogChanged);
    Ok(())
}

/// Dismisses an ambiguous ZIP from the review queue without extracting it (keeps it skipped).
pub fn dismiss_ambiguous_zip(db: &CatalogDb, id: i64) -> Result<()> {
    if let Some(rec) = db.get_ambiguous_zip_by_id(id)? {
        let _ = db.log_activity(
            "info",
            "zip_ambiguous_skipped",
            &format!("Skipped ambiguous ZIP: {}", rec.zip_path),
            Some(Path::new(&rec.zip_path)),
            None,
            None,
        );
    }
    db.delete_ambiguous_zip(id)
}

#[allow(clippy::too_many_arguments)]
fn process_loose_audio(
    source_path: &Path,
    format: AudioFormat,
    size: u64,
    output_dir: &Path,
    config: &AppConfig,
    genre_engine: &GenreEngine,
    db: &CatalogDb,
    batch_index: &mut BatchIndex,
    known_genres: &mut Vec<String>,
    batch_id: &str,
    dry_run: bool,
) -> Result<TrackStatus> {
    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("Invalid UTF-8 filename"))?
        .to_string();

    let parent_name = source_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|_| {
            // Only use parent folder hint if it's a subfolder inside watch_dir, not watch_dir itself
            config
                .watch_dir
                .as_ref()
                .and_then(|w| source_path.parent().map(|p| p != w.as_path()))
                .unwrap_or(false)
        });

    let meta = extract_metadata(
        source_path,
        genre_engine,
        MetadataHints {
            display_filename: Some(&file_name),
            parent_folder_name: parent_name,
            zip_name: None,
        },
    );

    let dup_res = check_duplicate_with_options(
        source_path,
        size,
        None,
        Some(format.ext_str()),
        meta.artist.as_deref(),
        meta.title.as_deref(),
        meta.duration_secs,
        meta.bitrate_kbps,
        meta.sample_rate_hz,
        config.dedupe_mode,
        config.dedupe_protect_mix_variants,
        config.dedupe_require_name_match,
        config.dedupe_prefer_higher_quality,
        db,
        batch_index,
    )?;

    let (status, folder_name, matched_dupe, dupe_reason, computed_hash, computed_fp, upgrade_note) =
        match dup_res {
            DuplicateCheckResult::Duplicate {
                matched_path,
                blake3_hash,
                audio_fp,
                reason,
                ..
            } => (
                TrackStatus::Dupe,
                "DUPES".to_string(),
                Some(matched_path),
                Some(reason),
                blake3_hash,
                audio_fp,
                None,
            ),
            DuplicateCheckResult::UpgradeCandidate {
                matched_path,
                blake3_hash,
                audio_fp,
                reason,
                ..
            } => {
                let (st, fld) = if let Some(ref genre) = meta.resolved_genre {
                    let resolved_folder = resolve_import_folder_name(
                        genre,
                        known_genres,
                        config,
                        db,
                        batch_id,
                        dry_run,
                    );
                    (TrackStatus::Sorted, resolved_folder)
                } else {
                    (TrackStatus::Unknown, "UNKNOWN".to_string())
                };
                (
                    st,
                    fld,
                    None,
                    Some(reason),
                    blake3_hash,
                    audio_fp,
                    Some(matched_path),
                )
            }
            DuplicateCheckResult::Unique {
                blake3_hash,
                audio_fp,
            } => {
                if let Some(ref genre) = meta.resolved_genre {
                    let resolved_folder = resolve_import_folder_name(
                        genre,
                        known_genres,
                        config,
                        db,
                        batch_id,
                        dry_run,
                    );
                    (
                        TrackStatus::Sorted,
                        resolved_folder,
                        None,
                        None,
                        blake3_hash,
                        audio_fp,
                        None,
                    )
                } else {
                    (
                        TrackStatus::Unknown,
                        "UNKNOWN".to_string(),
                        None,
                        None,
                        blake3_hash,
                        audio_fp,
                        None,
                    )
                }
            }
        };

    let target_dir = destination_dir_for_genre(output_dir, &folder_name);
    let dest_path = if dry_run {
        target_dir.join(&file_name)
    } else {
        if config.copy_instead_of_move
            && !has_enough_space(output_dir, size, config.low_disk_critical_gb)
        {
            return Err(anyhow!(
                "Insufficient disk space in {} to copy {}",
                output_dir.display(),
                file_name
            ));
        }
        fs::create_dir_all(&target_dir)?;
        let candidate = unique_destination_path(&target_dir, &file_name, status == TrackStatus::Dupe);
        if config.copy_instead_of_move {
            safe_copy_file(source_path, &candidate, size, computed_hash.as_deref())?;
        } else {
            safe_move_file(source_path, &candidate, size, computed_hash.as_deref())?;
        }
        candidate
    };

    let dest_str = dest_path.to_string_lossy().to_string();
    if status != TrackStatus::Dupe {
        batch_index.record_audio(
            size,
            dest_str.clone(),
            computed_hash.clone(),
            computed_fp.clone(),
            meta.duration_secs,
            format.ext_str().to_string(),
            meta.artist.clone(),
            meta.title.clone(),
            extract_mix_from_name_or_title(meta.title.as_deref(), &dest_path),
        );
    }

    if dry_run {
        let _ = db.log_activity(
            "info",
            "dry_run_preview",
            &format!("[DRY RUN] {} -> {}\\{}", file_name, folder_name, file_name),
            Some(source_path),
            Some(&dest_path),
            Some(batch_id),
        );
    } else {
        insert_track_record(
            db,
            &dest_path,
            source_path,
            None,
            &file_name,
            format,
            size,
            computed_hash,
            computed_fp,
            &folder_name,
            &meta,
            status,
            matched_dupe.clone(),
            dupe_reason,
            batch_id,
        )?;
        let action = match status {
            TrackStatus::Sorted => "sorted",
            TrackStatus::Unknown => "unknown",
            TrackStatus::Dupe => "dupe",
        };
        let verb = if config.copy_instead_of_move {
            "Copied"
        } else {
            "Moved"
        };
        let msg = if let Some(ref orig) = matched_dupe {
            format!("Duplicate {} -> DUPES ({verb}; matched {})", file_name, orig)
        } else if let Some(ref lower_orig) = upgrade_note {
            format!("{verb} higher-quality {} -> {}\\ (review duplicate {})", file_name, folder_name, lower_orig)
        } else {
            format!("{verb} {} -> {}\\", file_name, folder_name)
        };
        let _ = db.log_activity(
            "info",
            action,
            &msg,
            Some(source_path),
            Some(&dest_path),
            Some(batch_id),
        );
    }

    Ok(status)
}

struct ZipProcessStats {
    sorted: usize,
    unknown: usize,
    dupes: usize,
    verified_count: usize,
    failed_entries: usize,
    verified_all: bool,
}

struct BundleZipStats {
    verified_count: usize,
    failed_entries: usize,
}

fn quarantine_errored_zip(
    zip_path: &Path,
    output_dir: &Path,
    db: &CatalogDb,
    reason: &str,
    batch_id: &str,
) -> Result<PathBuf> {
    let errored_dir = output_dir.join("ERRORED");
    fs::create_dir_all(&errored_dir)?;
    let file_name = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("broken.zip");
    let safe_name = sanitize_windows_filename(file_name);
    let dest = unique_destination_path(&errored_dir, &safe_name, false);
    let size = fs::metadata(zip_path).map(|m| m.len()).unwrap_or(0);
    safe_move_file(zip_path, &dest, size, None)?;
    let _ = db.log_activity(
        "warn",
        "zip_errored",
        &format!("Moved broken ZIP {file_name} -> ERRORED\\ ({reason})"),
        Some(zip_path),
        Some(&dest),
        Some(batch_id),
    );
    Ok(dest)
}

#[allow(clippy::too_many_arguments)]
fn process_zip_archive<F>(
    watch_dir: &Path,
    zip_path: &Path,
    zip_size: u64,
    zip_mtime: i64,
    audio_entries: &[ZipAudioEntry],
    non_audio_names: &[String],
    output_dir: &Path,
    config: &AppConfig,
    genre_engine: &GenreEngine,
    db: &CatalogDb,
    batch_index: &mut BatchIndex,
    known_genres: &mut Vec<String>,
    batch_id: &str,
    dry_run: bool,
    cancel_flag: &AtomicBool,
    completed_units: &mut u64,
    total_units: u64,
    emit: &mut F,
) -> Result<ZipProcessStats>
where
    F: FnMut(EngineEvent),
{
    let zip_name = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive.zip")
        .to_string();

    if dry_run {
        let _ = db.log_activity(
            "info",
            "dry_run_zip",
            &format!(
                "[DRY RUN] Would extract & verify {} audio file(s) from {}",
                audio_entries.len(),
                zip_name
            ),
            Some(zip_path),
            Some(output_dir),
            Some(batch_id),
        );
        *completed_units += audio_entries.len() as u64;
        return Ok(ZipProcessStats {
            sorted: audio_entries.len(),
            unknown: 0,
            dupes: 0,
            verified_count: 0,
            failed_entries: 0,
            verified_all: false,
        });
    }

    let tmp_dir = output_dir.join(".muzjetter_tmp").join(Uuid::new_v4().to_string());
    fs::create_dir_all(&tmp_dir)?;

    let result = (|| -> Result<ZipProcessStats> {
        let zip_file = File::open(zip_path)?;
        let mut archive = ZipArchive::new(zip_file)?;

        let mut stats = ZipProcessStats {
            sorted: 0,
            unknown: 0,
            dupes: 0,
            verified_count: 0,
            failed_entries: 0,
            verified_all: false,
        };
        let mut dest_folders = BTreeSet::new();
        let already_extracted = db.load_scanned_zip_entries(watch_dir, zip_path)?;

        for (idx, entry_info) in audio_entries.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(anyhow!("Cancelled during ZIP extraction"));
            }

            let entry_key = (
                normalize_zip_entry_key(&entry_info.enclosed_path.to_string_lossy()),
                entry_info.crc32,
            );
            if already_extracted.contains(&entry_key) {
                stats.verified_count += 1;
                *completed_units += 1;
                continue;
            }

            emit(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::ExtractingZip,
                completed: idx as u64,
                total: audio_entries.len() as u64,
                current_item: entry_info.file_name.clone(),
                detail: format!("Extracting from {zip_name}"),
            }));

            let staged_path = tmp_dir.join(format!(
                "{}_{}",
                idx,
                sanitize_temp_filename(&entry_info.file_name)
            ));

            let entry_res = (|| -> Result<()> {
                let (written_bytes, computed_crc, computed_blake3) = {
                    let mut entry = archive.by_index(entry_info.index)?;
                    let mut out_file = File::create(&staged_path)?;
                    let mut crc_hasher = crc32fast::Hasher::new();
                    let mut b3_hasher = blake3::Hasher::new();
                    let mut buf = [0u8; 64 * 1024];
                    let mut total_written = 0u64;

                    loop {
                        let n = entry.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        out_file.write_all(&buf[..n])?;
                        crc_hasher.update(&buf[..n]);
                        b3_hasher.update(&buf[..n]);
                        total_written += n as u64;
                    }
                    out_file.sync_all()?;
                    (
                        total_written,
                        crc_hasher.finalize(),
                        b3_hasher.finalize().to_hex().to_string(),
                    )
                };

                emit(EngineEvent::TaskUpdated(TaskProgress {
                    kind: TaskKind::VerifyingZip,
                    completed: idx as u64 + 1,
                    total: audio_entries.len() as u64,
                    current_item: entry_info.file_name.clone(),
                    detail: format!("CRC32 & size check ({}/{})", idx + 1, audio_entries.len()),
                }));

                if written_bytes != entry_info.uncompressed_size {
                    return Err(anyhow!(
                        "Size mismatch for {} in {}: expected {} bytes, got {}",
                        entry_info.file_name,
                        zip_name,
                        entry_info.uncompressed_size,
                        written_bytes
                    ));
                }
                if computed_crc != entry_info.crc32 {
                    return Err(anyhow!(
                        "CRC32 mismatch for {} in {}: expected {:#010x}, got {:#010x}",
                        entry_info.file_name,
                        zip_name,
                        entry_info.crc32,
                        computed_crc
                    ));
                }

                let meta = extract_metadata(
                    &staged_path,
                    genre_engine,
                    MetadataHints {
                        display_filename: Some(&entry_info.file_name),
                        parent_folder_name: entry_info.parent_folder_name.as_deref(),
                        zip_name: Some(&zip_name),
                    },
                );

                let dup_res = check_duplicate_with_options(
                    &staged_path,
                    written_bytes,
                    Some(computed_blake3.clone()),
                    Some(entry_info.format.ext_str()),
                    meta.artist.as_deref(),
                    meta.title.as_deref(),
                    meta.duration_secs,
                    meta.bitrate_kbps,
                    meta.sample_rate_hz,
                    config.dedupe_mode,
                    config.dedupe_protect_mix_variants,
                    config.dedupe_require_name_match,
                    config.dedupe_prefer_higher_quality,
                    db,
                    batch_index,
                )?;

                let (status, folder_name, matched_dupe, dupe_reason, computed_fp) = match dup_res {
                    DuplicateCheckResult::Duplicate {
                        matched_path,
                        audio_fp,
                        reason,
                        ..
                    } => (
                        TrackStatus::Dupe,
                        "DUPES".to_string(),
                        Some(matched_path),
                        Some(reason),
                        audio_fp,
                    ),
                    DuplicateCheckResult::UpgradeCandidate {
                        audio_fp,
                        reason,
                        ..
                    } => {
                        let (st, fld) = if let Some(ref genre) = meta.resolved_genre {
                            let resolved_folder = resolve_import_folder_name(
                                genre,
                                known_genres,
                                config,
                                db,
                                batch_id,
                                dry_run,
                            );
                            (TrackStatus::Sorted, resolved_folder)
                        } else {
                            (TrackStatus::Unknown, "UNKNOWN".to_string())
                        };
                        (st, fld, None, Some(reason), audio_fp)
                    }
                    DuplicateCheckResult::Unique { audio_fp, .. } => {
                        if let Some(ref genre) = meta.resolved_genre {
                            let resolved_folder = resolve_import_folder_name(
                                genre,
                                known_genres,
                                config,
                                db,
                                batch_id,
                                dry_run,
                            );
                            (TrackStatus::Sorted, resolved_folder, None, None, audio_fp)
                        } else {
                            (TrackStatus::Unknown, "UNKNOWN".to_string(), None, None, audio_fp)
                        }
                    }
                };

                let target_dir = destination_dir_for_genre(output_dir, &folder_name);
                fs::create_dir_all(&target_dir)?;
                let safe_dest_name = sanitize_windows_filename(&entry_info.file_name);
                let dest_path = unique_destination_path(
                    &target_dir,
                    &safe_dest_name,
                    status == TrackStatus::Dupe,
                );
                safe_move_file(&staged_path, &dest_path, written_bytes, Some(&computed_blake3))?;

                let dest_meta = fs::metadata(&dest_path)?;
                if dest_meta.len() != entry_info.uncompressed_size {
                    return Err(anyhow!(
                        "Destination size check failed for {}",
                        dest_path.display()
                    ));
                }

                let dest_str = dest_path.to_string_lossy().to_string();
                if status != TrackStatus::Dupe {
                    batch_index.record_audio(
                        written_bytes,
                        dest_str.clone(),
                        Some(computed_blake3.clone()),
                        computed_fp.clone(),
                        meta.duration_secs,
                        entry_info.format.ext_str().to_string(),
                        meta.artist.clone(),
                        meta.title.clone(),
                        extract_mix_from_name_or_title(meta.title.as_deref(), &dest_path),
                    );
                }

                let stored_file_name = dest_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&safe_dest_name)
                    .to_string();

                insert_track_record(
                    db,
                    &dest_path,
                    zip_path,
                    Some(zip_path),
                    &stored_file_name,
                    entry_info.format,
                    written_bytes,
                    Some(computed_blake3),
                    computed_fp,
                    &folder_name,
                    &meta,
                    status,
                    matched_dupe,
                    dupe_reason,
                    batch_id,
                )?;

                db.record_scanned_zip_entry(
                    watch_dir,
                    zip_path,
                    &entry_info.enclosed_path.to_string_lossy(),
                    entry_info.uncompressed_size,
                    entry_info.crc32,
                    &dest_path,
                )?;

                dest_folders.insert(folder_name);
                match status {
                    TrackStatus::Sorted => stats.sorted += 1,
                    TrackStatus::Unknown => stats.unknown += 1,
                    TrackStatus::Dupe => stats.dupes += 1,
                }
                stats.verified_count += 1;
                Ok(())
            })();

            if let Err(entry_err) = entry_res {
                let _ = fs::remove_file(&staged_path);
                stats.failed_entries += 1;
                let _ = db.log_activity(
                    "warn",
                    "zip_entry_error",
                    &format!(
                        "Skipped broken entry {} in {}: {}",
                        entry_info.file_name, zip_name, entry_err
                    ),
                    Some(zip_path),
                    None,
                    Some(batch_id),
                );
            }

            *completed_units += 1;

            emit(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::Organizing,
                completed: *completed_units,
                total: total_units,
                current_item: entry_info.file_name.clone(),
                detail: format!("Extracted from {zip_name}"),
            }));
        }

        if stats.failed_entries == 0
            && stats.verified_count == audio_entries.len()
            && !audio_entries.is_empty()
        {
            stats.verified_all = true;
            let dests_vec: Vec<String> = dest_folders.into_iter().collect();
            db.upsert_pending_zip(
                zip_path,
                zip_size,
                zip_mtime,
                audio_entries.len(),
                stats.verified_count,
                non_audio_names,
                &dests_vec,
            )?;
            db.record_scanned_source_file(
                watch_dir,
                zip_path,
                "zip_archive",
                zip_size,
                zip_mtime,
                "processed",
                None,
            )?;
            let _ = db.log_activity(
                "info",
                "zip_verified",
                &format!(
                    "Extracted & CRC-verified {}/{} audio files from {} (awaiting user delete confirmation)",
                    stats.verified_count,
                    audio_entries.len(),
                    zip_name
                ),
                Some(zip_path),
                Some(output_dir),
                Some(batch_id),
            );
        }

        Ok(stats)
    })();

    let _ = fs::remove_dir_all(&tmp_dir);
    result
}

#[allow(clippy::too_many_arguments)]
fn process_bundle_zip_archive<F>(
    watch_dir: &Path,
    zip_path: &Path,
    zip_size: u64,
    zip_mtime: i64,
    kind: ZipKind,
    all_entries: &[ZipGenericEntry],
    output_dir: &Path,
    db: &CatalogDb,
    batch_id: &str,
    dry_run: bool,
    cancel_flag: &AtomicBool,
    completed_units: &mut u64,
    total_units: u64,
    emit: &mut F,
) -> Result<BundleZipStats>
where
    F: FnMut(EngineEvent),
{
    let (bucket_name, file_kind, action_name, fallback_name) = match kind {
        ZipKind::SamplePack => (
            "SAMPLEPACKS",
            "sample_pack_zip",
            "sample_pack_extracted",
            "Sample Pack",
        ),
        ZipKind::AppPackage => ("APPS", "app_zip", "app_extracted", "App Package"),
        ZipKind::MusicTracks | ZipKind::Ambiguous => {
            return Err(anyhow!("Unexpected ZIP kind in bundle extractor"))
        }
    };

    let zip_name = zip_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archive.zip")
        .to_string();
    let raw_stem = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(fallback_name);
    let sanitized_folder = {
        let s = sanitize_windows_folder_name(raw_stem);
        if s.is_empty() {
            fallback_name.to_string()
        } else {
            s
        }
    };

    if dry_run {
        let _ = db.log_activity(
            "info",
            "dry_run_bundle_zip",
            &format!(
                "[DRY RUN] Would extract & verify {} file(s) from {} -> {}\\{}",
                all_entries.len(),
                zip_name,
                bucket_name,
                sanitized_folder
            ),
            Some(zip_path),
            Some(&output_dir.join(bucket_name).join(&sanitized_folder)),
            Some(batch_id),
        );
        *completed_units += all_entries.len() as u64;
        return Ok(BundleZipStats {
            verified_count: 0,
            failed_entries: 0,
        });
    }

    let tmp_dir = output_dir.join(".muzjetter_tmp").join(Uuid::new_v4().to_string());
    fs::create_dir_all(&tmp_dir)?;

    let common_root = single_wrapper_root(all_entries);

    struct BundleExtractOut {
        verified_count: usize,
        failed_entries: usize,
        moved_dest: Option<(PathBuf, String)>,
    }

    let extract_res = (|| -> Result<BundleExtractOut> {
        let zip_file = File::open(zip_path)?;
        let mut archive = ZipArchive::new(zip_file)?;
        let mut verified_count = 0usize;
        let mut failed_entries = 0usize;

        for (idx, entry_info) in all_entries.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(anyhow!("Cancelled during archive extraction"));
            }

            let raw_rel_path = match &common_root {
                Some(prefix) => entry_info
                    .enclosed_path
                    .strip_prefix(prefix)
                    .unwrap_or(&entry_info.enclosed_path)
                    .to_path_buf(),
                None => entry_info.enclosed_path.clone(),
            };
            let rel_path: PathBuf = raw_rel_path
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(os) => {
                        Some(sanitize_windows_filename(&os.to_string_lossy()))
                    }
                    _ => None,
                })
                .collect();

            let display_entry = rel_path.to_string_lossy().to_string();
            emit(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::ExtractingZip,
                completed: idx as u64,
                total: all_entries.len() as u64,
                current_item: display_entry.clone(),
                detail: format!("Extracting to {bucket_name}\\{sanitized_folder}"),
            }));

            let staged_path = tmp_dir.join(&rel_path);

            let entry_res = (|| -> Result<()> {
                if let Some(parent) = staged_path.parent() {
                    fs::create_dir_all(parent)?;
                }

                let (written_bytes, computed_crc) = {
                    let mut entry = archive.by_index(entry_info.index)?;
                    let mut out_file = File::create(&staged_path)?;
                    let mut crc_hasher = crc32fast::Hasher::new();
                    let mut buf = [0u8; 64 * 1024];
                    let mut total_written = 0u64;

                    loop {
                        let n = entry.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        out_file.write_all(&buf[..n])?;
                        crc_hasher.update(&buf[..n]);
                        total_written += n as u64;
                    }
                    out_file.sync_all()?;
                    (total_written, crc_hasher.finalize())
                };

                emit(EngineEvent::TaskUpdated(TaskProgress {
                    kind: TaskKind::VerifyingZip,
                    completed: idx as u64 + 1,
                    total: all_entries.len() as u64,
                    current_item: display_entry.clone(),
                    detail: format!("CRC32 & size check ({}/{})", idx + 1, all_entries.len()),
                }));

                if written_bytes != entry_info.uncompressed_size {
                    return Err(anyhow!(
                        "Size mismatch for {} in {}: expected {} bytes, got {}",
                        display_entry,
                        zip_name,
                        entry_info.uncompressed_size,
                        written_bytes
                    ));
                }
                if computed_crc != entry_info.crc32 {
                    return Err(anyhow!(
                        "CRC32 mismatch for {} in {}: expected {:#010x}, got {:#010x}",
                        display_entry,
                        zip_name,
                        entry_info.crc32,
                        computed_crc
                    ));
                }

                Ok(())
            })();

            match entry_res {
                Ok(()) => verified_count += 1,
                Err(entry_err) => {
                    let _ = fs::remove_file(&staged_path);
                    failed_entries += 1;
                    let _ = db.log_activity(
                        "warn",
                        "zip_entry_error",
                        &format!(
                            "Skipped broken entry {} in {}: {}",
                            display_entry, zip_name, entry_err
                        ),
                        Some(zip_path),
                        None,
                        Some(batch_id),
                    );
                }
            }

            *completed_units += 1;
            emit(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::Organizing,
                completed: *completed_units,
                total: total_units,
                current_item: display_entry,
                detail: format!("Verified in {bucket_name}\\{sanitized_folder}"),
            }));
        }

        let moved_dest = if verified_count > 0 {
            let bucket_root = output_dir.join(bucket_name);
            fs::create_dir_all(&bucket_root)?;
            let (dest_folder, final_folder_name) =
                unique_folder_path(&bucket_root, &sanitized_folder);
            move_directory_verified(&tmp_dir, &dest_folder)?;
            Some((dest_folder, final_folder_name))
        } else {
            None
        };

        Ok(BundleExtractOut {
            verified_count,
            failed_entries,
            moved_dest,
        })
    })();

    let _ = fs::remove_dir_all(&tmp_dir);
    let BundleExtractOut {
        verified_count,
        failed_entries,
        moved_dest,
    } = extract_res?;

    if failed_entries == 0 {
        if let Some((dest_folder, final_folder_name)) = moved_dest {
            let dest_label = format!("{bucket_name}\\{final_folder_name}");
            db.upsert_pending_zip(
                zip_path,
                zip_size,
                zip_mtime,
                all_entries.len(),
                verified_count,
                &[],
                std::slice::from_ref(&dest_label),
            )?;
            db.record_scanned_source_file(
                watch_dir,
                zip_path,
                file_kind,
                zip_size,
                zip_mtime,
                "processed",
                Some(&dest_label),
            )?;
            let _ = db.log_activity(
                "info",
                action_name,
                &format!(
                    "Extracted & CRC-verified {verified_count}/{} files from {} -> {}",
                    all_entries.len(),
                    zip_name,
                    dest_label
                ),
                Some(zip_path),
                Some(&dest_folder),
                Some(batch_id),
            );
        }
    }

    Ok(BundleZipStats {
        verified_count,
        failed_entries,
    })
}

/// If all ZIP entries live inside a single top-level directory (e.g. `MyPack/perc_01.wav`),
/// returns that wrapper directory component so extraction avoids double-nesting folders.
fn single_wrapper_root(entries: &[ZipGenericEntry]) -> Option<PathBuf> {
    if entries.is_empty() {
        return None;
    }
    let mut root_name: Option<std::ffi::OsString> = None;
    for e in entries {
        let mut comps = e.enclosed_path.components();
        let first = comps.next()?;
        // Entry at the root of the ZIP has no wrapper folder
        comps.next()?;
        match &root_name {
            Some(existing) if existing != first.as_os_str() => return None,
            None => root_name = Some(first.as_os_str().to_os_string()),
            _ => {}
        }
    }
    root_name.map(PathBuf::from)
}

fn unique_folder_path(parent: &Path, desired_name: &str) -> (PathBuf, String) {
    let candidate = parent.join(desired_name);
    if !candidate.exists() {
        return (candidate, desired_name.to_string());
    }
    let mut idx = 2usize;
    loop {
        let name = format!("{desired_name} ({idx})");
        let next = parent.join(&name);
        if !next.exists() {
            return (next, name);
        }
        idx += 1;
    }
}

fn move_directory_verified(src: &Path, dest: &Path) -> Result<()> {
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    // Fallback recursive copy + verify
    fs::create_dir_all(dest)?;
    for entry in walkdir::WalkDir::new(src).follow_links(false) {
        let entry = entry?;
        let rel = entry.path().strip_prefix(src)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            let size = entry.metadata()?.len();
            safe_move_file(entry.path(), &target, size, None)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_track_record(
    db: &CatalogDb,
    dest_path: &Path,
    original_path: &Path,
    source_zip: Option<&Path>,
    file_name: &str,
    format: AudioFormat,
    file_size: u64,
    blake3_hash: Option<String>,
    audio_fp: Option<String>,
    genre: &str,
    meta: &TrackMetadata,
    status: TrackStatus,
    duplicate_of_path: Option<String>,
    dupe_reason: Option<String>,
    batch_id: &str,
) -> Result<()> {
    let record = NewTrack {
        file_path: dest_path.to_string_lossy().to_string(),
        original_path: original_path.to_string_lossy().to_string(),
        source_zip: source_zip.map(|p| p.to_string_lossy().to_string()),
        file_name: file_name.to_string(),
        extension: format.ext_str().to_string(),
        file_size,
        blake3_hash,
        genre: genre.to_string(),
        genre_source: meta
            .genre_source
            .unwrap_or(GenreSource::Unknown)
            .as_str()
            .to_string(),
        raw_tag_genre: meta.raw_genre.clone(),
        artist: meta.artist.clone(),
        title: meta.title.clone(),
        album: meta.album.clone(),
        bpm: meta.bpm,
        duration_secs: meta.duration_secs,
        comment: meta.comment.clone(),
        musical_key: meta.musical_key.clone(),
        file_mtime: file_mtime_epoch(dest_path),
        bitrate_kbps: meta.bitrate_kbps,
        sample_rate_hz: meta.sample_rate_hz,
        audio_fp,
        status,
        duplicate_of_path,
        dupe_reason,
        batch_id: batch_id.to_string(),
    };
    db.insert_track(&record)?;
    Ok(())
}

/// Copies a file safely to `.muzpart`, verifies size & BLAKE3 hash, and renames atomically,
/// leaving `src` untouched.
pub fn safe_copy_file(
    src: &Path,
    dest: &Path,
    expected_size: u64,
    expected_blake3: Option<&str>,
) -> Result<()> {
    copy_verified_part(src, dest, expected_size, expected_blake3)
}

/// Moves a file safely. Uses atomic `rename` on the same volume, or copies to `.muzpart`,
/// verifies size & BLAKE3 hash, renames atomically, and deletes the source across volumes.
pub fn safe_move_file(
    src: &Path,
    dest: &Path,
    expected_size: u64,
    expected_blake3: Option<&str>,
) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }

    copy_verified_part(src, dest, expected_size, expected_blake3)?;

    fs::remove_file(src)
        .with_context(|| format!("Copied to {} but failed to remove source {}", dest.display(), src.display()))?;
    Ok(())
}

fn copy_verified_part(
    src: &Path,
    dest: &Path,
    expected_size: u64,
    expected_blake3: Option<&str>,
) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_name = format!(
        "{}.{}.muzpart",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file"),
        Uuid::new_v4()
    );
    let tmp_dest = dest
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(tmp_name);

    let copy_res = (|| -> Result<()> {
        let mut reader = File::open(src)?;
        let mut writer = File::create(&tmp_dest)?;
        let mut hasher = blake3::Hasher::new();
        let mut buf = [0u8; 64 * 1024];
        let mut total = 0u64;

        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            total += n as u64;
        }
        writer.sync_all()?;

        if total != expected_size {
            return Err(anyhow!(
                "Verified copy size mismatch: expected {}, copied {}",
                expected_size,
                total
            ));
        }

        let copied_hash = hasher.finalize().to_hex().to_string();
        if let Some(expected_h) = expected_blake3 {
            if copied_hash != expected_h {
                return Err(anyhow!("Verified copy BLAKE3 hash mismatch"));
            }
        } else {
            let src_hash = compute_blake3(src)?;
            if copied_hash != src_hash {
                return Err(anyhow!("Verified copy BLAKE3 hash verification failed"));
            }
        }

        fs::rename(&tmp_dest, dest)?;
        Ok(())
    })();

    if let Err(err) = copy_res {
        let _ = fs::remove_file(&tmp_dest);
        return Err(err);
    }

    Ok(())
}

/// Deletes one or more verified pending ZIPs (multi-select support).
/// By default (`permanent == false`), sends files to the Windows Recycle Bin via `trash::delete`.
pub fn delete_pending_zips(
    db: &CatalogDb,
    ids: &[i64],
    permanent: bool,
) -> Vec<ZipDeleteResult> {
    let mut results = Vec::with_capacity(ids.len());
    for &id in ids {
        let Ok(Some(record)) = db.get_pending_zip_by_id(id) else {
            results.push(ZipDeleteResult {
                id,
                zip_path: String::new(),
                success: false,
                error: Some("ZIP record not found".to_string()),
            });
            continue;
        };

        let path = PathBuf::from(&record.zip_path);
        let op_res = remove_file_to_trash_or_disk(&path, permanent);

        match op_res {
            Ok(()) => {
                let status = if permanent {
                    ZipCleanupStatus::DeletedPermanent
                } else {
                    ZipCleanupStatus::DeletedRecycleBin
                };
                let _ = db.mark_zip_status(id, status);
                let action = if permanent {
                    "zip_deleted_permanent"
                } else {
                    "zip_deleted_recycle_bin"
                };
                let verb = if permanent {
                    "Permanently deleted"
                } else {
                    "Moved to Recycle Bin"
                };
                let _ = db.log_activity(
                    "info",
                    action,
                    &format!("{verb}: {}", record.zip_path),
                    Some(&path),
                    None,
                    None,
                );
                results.push(ZipDeleteResult {
                    id,
                    zip_path: record.zip_path,
                    success: true,
                    error: None,
                });
            }
            Err(err) => {
                let msg = format!("{err}");
                let _ = db.log_activity(
                    "error",
                    "zip_delete_error",
                    &format!("Failed to delete {}: {}", record.zip_path, msg),
                    Some(&path),
                    None,
                    None,
                );
                results.push(ZipDeleteResult {
                    id,
                    zip_path: record.zip_path,
                    success: false,
                    error: Some(msg),
                });
            }
        }
    }
    results
}

/// Deletes one or more library tracks (across All/Sorted/UNKNOWN/DUPES) from disk and SQLite.
/// By default (`permanent == false`), sends files to the Windows Recycle Bin via `trash::delete`.
pub fn delete_tracks(db: &CatalogDb, ids: &[i64], permanent: bool) -> Vec<TrackDeleteResult> {
    let mut results = Vec::with_capacity(ids.len());
    for &id in ids {
        let Ok(Some(track)) = db.get_track_by_id(id) else {
            results.push(TrackDeleteResult {
                id,
                file_path: String::new(),
                success: false,
                error: Some("Track record not found".to_string()),
            });
            continue;
        };

        let path = PathBuf::from(&track.file_path);
        match remove_file_to_trash_or_disk(&path, permanent) {
            Ok(()) => {
                let _ = db.delete_track_by_id(id);
                let action = if permanent {
                    "track_deleted_permanent"
                } else {
                    "track_deleted_recycle_bin"
                };
                let verb = if permanent {
                    "Permanently deleted"
                } else {
                    "Moved to Recycle Bin"
                };
                let _ = db.log_activity(
                    "info",
                    action,
                    &format!("{verb}: {}", track.file_path),
                    Some(&path),
                    None,
                    None,
                );
                results.push(TrackDeleteResult {
                    id,
                    file_path: track.file_path,
                    success: true,
                    error: None,
                });
            }
            Err(err) => {
                let msg = format!("{err}");
                let _ = db.log_activity(
                    "error",
                    "track_delete_error",
                    &format!("Failed to delete {}: {}", track.file_path, msg),
                    Some(&path),
                    None,
                    None,
                );
                results.push(TrackDeleteResult {
                    id,
                    file_path: track.file_path,
                    success: false,
                    error: Some(msg),
                });
            }
        }
    }
    results
}

fn remove_file_to_trash_or_disk(path: &Path, permanent: bool) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    if permanent {
        fs::remove_file(path).map_err(anyhow::Error::from)
    } else {
        trash::delete(path).map_err(|e| anyhow!("Recycle Bin error: {e}"))
    }
}

/// Marks one or more pending ZIPs as Kept so they leave the cleanup queue and are not re-extracted.
pub fn keep_pending_zips(db: &CatalogDb, ids: &[i64]) -> Result<usize> {
    let mut count = 0usize;
    for &id in ids {
        if let Some(rec) = db.get_pending_zip_by_id(id)? {
            db.mark_zip_status(id, ZipCleanupStatus::Kept)?;
            let _ = db.log_activity(
                "info",
                "zip_kept",
                &format!("Kept ZIP archive: {}", rec.zip_path),
                Some(Path::new(&rec.zip_path)),
                None,
                None,
            );
            count += 1;
        }
    }
    Ok(count)
}

/// Manually reassigns a track in Organizer mode (updates embedded Genre tag and moves into `<output_dir>\MUSIC\<new_genre>\`).
pub fn reassign_track_genre(
    db: &CatalogDb,
    output_dir: &Path,
    track_id: i64,
    new_genre: &str,
) -> Result<PathBuf> {
    reassign_track_genre_with_mode(db, Some(output_dir), track_id, new_genre, LibraryMode::Organizer)
}

/// Manually reassigns a track's genre respecting `LibraryMode`:
/// - `InPlaceTagger`: writes the Genre tag into the audio file in place and leaves its path untouched.
/// - `Organizer`: writes the Genre tag into the audio file and moves it into `<output_dir>\MUSIC\<new_genre>\`,
///   and removes the vacated source genre folder if it becomes empty.
pub fn reassign_track_genre_with_mode(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    track_id: i64,
    new_genre: &str,
    mode: LibraryMode,
) -> Result<PathBuf> {
    reassign_track_genre_with_options(db, output_dir, track_id, new_genre, mode, true)
}

/// Manually reassigns a track's genre with explicit control over embedded audio tag writing (`write_tags`).
pub fn reassign_track_genre_with_options(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    track_id: i64,
    new_genre: &str,
    mode: LibraryMode,
    write_tags: bool,
) -> Result<PathBuf> {
    let track = db
        .get_track_by_id(track_id)?
        .ok_or_else(|| anyhow!("Track #{track_id} not found"))?;

    let src = PathBuf::from(&track.file_path);
    if !src.exists() {
        return Err(anyhow!("File does not exist on disk: {}", src.display()));
    }

    if mode == LibraryMode::InPlaceTagger {
        let trimmed = new_genre.trim();
        if trimmed.is_empty() {
            return Err(anyhow!("Genre name cannot be empty"));
        }
        let (new_size, new_mtime, new_hash, tag_genre) = if write_tags {
            rewrite_audio_genre_tag(&src, trimmed)?;
            let sz = fs::metadata(&src)?.len();
            let mt = file_mtime_epoch(&src);
            let h = compute_blake3(&src).ok();
            (sz, mt, h, Some(trimmed.to_string()))
        } else {
            (
                track.file_size,
                track.file_mtime,
                track.blake3_hash.clone(),
                track.raw_tag_genre.clone(),
            )
        };
        db.update_track_metadata_in_place(
            track_id,
            trimmed,
            tag_genre.as_deref(),
            "Manual",
            track.artist.as_deref(),
            track.title.as_deref(),
            track.album.as_deref(),
            track.bpm,
            track.comment.as_deref(),
            track.musical_key.as_deref(),
            TrackStatus::Sorted,
            new_size,
            new_mtime,
            new_hash.as_deref(),
        )?;
        let _ = db.log_activity(
            "info",
            "tag_edit_in_place",
            &format!(
                "Reassigned {} (Genre -> {}, {})",
                track.file_name,
                trimmed,
                if write_tags { "embedded tag updated" } else { "catalog only" }
            ),
            Some(&src),
            Some(&src),
            None,
        );
        return Ok(src);
    }

    let out_dir = output_dir.ok_or_else(|| anyhow!("Output folder is not configured"))?;
    let clean_genre = sanitize_windows_folder_name(new_genre);
    if clean_genre.is_empty() {
        return Err(anyhow!("Genre name cannot be empty"));
    }

    if write_tags {
        if let Err(err) = rewrite_audio_genre_tag(&src, &clean_genre) {
            tracing::warn!(
                "Could not write embedded genre tag on {} before moving: {err}",
                src.display()
            );
        }
    }
    let current_size = fs::metadata(&src).map(|m| m.len()).unwrap_or(track.file_size);
    let current_hash = compute_blake3(&src).ok().or_else(|| track.blake3_hash.clone());
    let old_parent = src.parent().map(Path::to_path_buf);

    let target_dir = destination_dir_for_genre(out_dir, &clean_genre);
    fs::create_dir_all(&target_dir)?;
    let same_dir = old_parent
        .as_deref()
        .is_some_and(|p| paths_refer_to_same_dir(p, &target_dir));
    let dest = if same_dir {
        src.clone()
    } else {
        let candidate = unique_destination_path(&target_dir, &track.file_name, false);
        safe_move_file(&src, &candidate, current_size, current_hash.as_deref())?;
        candidate
    };

    if !same_dir {
        if let Some(ref vacated_dir) = old_parent {
            let _ = remove_empty_genre_dir_if_safe(vacated_dir, out_dir);
        }
    }

    let dest_size = fs::metadata(&dest).map(|m| m.len()).unwrap_or(current_size);
    let dest_mtime = file_mtime_epoch(&dest);
    let recorded_tag_genre = if write_tags {
        Some(clean_genre.as_str())
    } else {
        track.raw_tag_genre.as_deref()
    };
    db.update_track_genre_and_path(
        track_id,
        &dest,
        &clean_genre,
        TrackStatus::Sorted,
        "Manual",
    )?;
    db.update_track_metadata_in_place(
        track_id,
        &clean_genre,
        recorded_tag_genre,
        "Manual",
        track.artist.as_deref(),
        track.title.as_deref(),
        track.album.as_deref(),
        track.bpm,
        track.comment.as_deref(),
        track.musical_key.as_deref(),
        TrackStatus::Sorted,
        dest_size,
        dest_mtime,
        current_hash.as_deref(),
    )?;
    let _ = db.log_activity(
        "info",
        "manual_reclassify",
        &format!("Moved {} -> {}\\", track.file_name, clean_genre),
        Some(&src),
        Some(&dest),
        None,
    );

    Ok(dest)
}

/// Merges every track in `source_genre` into `target_genre`, optionally rewriting embedded tags,
/// and removes the emptied source genre folder on disk when safe (ignoring Windows shell junk).
pub fn merge_genre_folder(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    source_genre: &str,
    target_genre: &str,
    mode: LibraryMode,
    write_tags: bool,
) -> Result<MergeGenreFolderSummary> {
    merge_genre_folder_with_progress(
        db,
        output_dir,
        source_genre,
        target_genre,
        mode,
        write_tags,
        None,
        |_, _, _| {},
    )
}

/// Merges every track in `source_genre` into `target_genre` while reporting per-track progress
/// and checking optional cancellation.
#[allow(clippy::too_many_arguments)]
pub fn merge_genre_folder_with_progress<F>(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    source_genre: &str,
    target_genre: &str,
    mode: LibraryMode,
    write_tags: bool,
    cancel_flag: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<MergeGenreFolderSummary>
where
    F: FnMut(u64, u64, &str),
{
    let source_trimmed = source_genre.trim();
    let target_trimmed = target_genre.trim();
    if source_trimmed.is_empty() || target_trimmed.is_empty() {
        return Err(anyhow!("Source and target genre names cannot be empty"));
    }

    let matching_tracks = db.list_tracks_filtered_multi(
        TrackFilter::All,
        "",
        &[source_trimmed.to_string()],
        false,
        false,
        1_000_000,
    )?;

    let total = matching_tracks.len() as u64;
    on_progress(0, total, "Preparing merge...");

    let mut source_dir_candidates: Vec<PathBuf> = Vec::new();
    let mut target_dir_opt: Option<PathBuf> = None;
    let mut had_existing_source_dir = false;
    if mode == LibraryMode::Organizer {
        if let Some(out_dir) = output_dir {
            let clean_target = sanitize_windows_folder_name(target_trimmed);
            let target_dir = destination_dir_for_genre(out_dir, &clean_target);
            target_dir_opt = Some(target_dir.clone());
            let clean_source = sanitize_windows_folder_name(source_trimmed);

            let mut candidates: Vec<PathBuf> = Vec::new();
            for t in &matching_tracks {
                if let Some(parent) = Path::new(&t.file_path).parent() {
                    let pb = parent.to_path_buf();
                    if !candidates.iter().any(|existing| paths_refer_to_same_dir(existing, &pb)) {
                        candidates.push(pb);
                    }
                }
            }
            if !clean_source.is_empty() && !is_utility_bucket_name(&clean_source) {
                candidates.push(out_dir.join(MUSIC_ROOT_FOLDER).join(&clean_source));
                candidates.push(out_dir.join(&clean_source));
            }
            if !source_trimmed.eq_ignore_ascii_case(&clean_source)
                && !is_utility_bucket_name(source_trimmed)
            {
                candidates.push(out_dir.join(MUSIC_ROOT_FOLDER).join(source_trimmed));
            }

            for dir in candidates {
                if !paths_refer_to_same_dir(&dir, &target_dir)
                    && !source_dir_candidates
                        .iter()
                        .any(|existing| paths_refer_to_same_dir(existing, &dir))
                {
                    source_dir_candidates.push(dir);
                }
            }
            had_existing_source_dir = source_dir_candidates.iter().any(|d| d.is_dir());
        }
    }

    let mut tracks_moved = 0usize;
    let mut tracks_failed = 0usize;
    let mut cancelled = false;
    for t in &matching_tracks {
        if cancel_flag.is_some_and(|c| c.load(Ordering::Relaxed)) {
            cancelled = true;
            break;
        }
        on_progress((tracks_moved + tracks_failed) as u64, total, &t.file_name);
        match reassign_track_genre_with_options(
            db,
            output_dir,
            t.id,
            target_trimmed,
            mode,
            write_tags,
        ) {
            Ok(_) => tracks_moved += 1,
            Err(err) => {
                tracks_failed += 1;
                tracing::warn!("Merge genre track #{} failed: {err}", t.id);
            }
        }
        on_progress((tracks_moved + tracks_failed) as u64, total, &t.file_name);
    }

    let mut empty_folder_removed = false;
    if !cancelled && mode == LibraryMode::Organizer {
        if let (Some(out_dir), Some(target_dir)) = (output_dir, target_dir_opt.as_ref()) {
            on_progress(total, total, "Cleaning up empty source folder...");
            for dir in &source_dir_candidates {
                if !paths_refer_to_same_dir(dir, target_dir) {
                    let _ = remove_empty_genre_dir_if_safe(dir, out_dir);
                }
            }
            if had_existing_source_dir {
                empty_folder_removed = source_dir_candidates.iter().all(|d| !d.is_dir());
            }
        }
    }

    let folder_note = if cancelled {
        "cancelled".to_string()
    } else if mode == LibraryMode::InPlaceTagger {
        "in-place mode".to_string()
    } else if empty_folder_removed {
        "empty folder removed".to_string()
    } else {
        "folder kept or absent".to_string()
    };
    let _ = db.log_activity(
        if tracks_failed == 0 && !cancelled { "info" } else { "warn" },
        "merge_genre_folder",
        &format!(
            "Merged {tracks_moved} track(s) \"{source_trimmed}\" -> \"{target_trimmed}\" ({folder_note}, failed: {tracks_failed})"
        ),
        None,
        None,
        None,
    );

    Ok(MergeGenreFolderSummary {
        source_genre: source_trimmed.to_string(),
        target_genre: target_trimmed.to_string(),
        tracks_moved,
        tracks_failed,
        empty_folder_removed,
    })
}

fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(windows)]
    {
        let na = normalize_db_path(a);
        let nb = normalize_db_path(b);
        if na == nb {
            return true;
        }
    }
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    false
}

fn is_windows_shell_junk_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("thumbs.db") || name.eq_ignore_ascii_case("desktop.ini")
}

fn dir_contains_only_shell_junk_or_empty_dirs(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let Ok(ft) = entry.file_type() else {
            return false;
        };
        if ft.is_symlink() {
            return false;
        }
        if ft.is_dir() {
            if !dir_contains_only_shell_junk_or_empty_dirs(&entry.path()) {
                return false;
            }
        } else if ft.is_file() {
            let name = entry.file_name();
            if !is_windows_shell_junk_name(&name.to_string_lossy()) {
                return false;
            }
        } else {
            return false;
        }
    }
    true
}

fn remove_junk_and_empty_dir_recursive(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            return false;
        };
        if ft.is_dir() {
            if !remove_junk_and_empty_dir_recursive(&path) {
                return false;
            }
        } else if ft.is_file() {
            #[cfg(windows)]
            #[allow(clippy::permissions_set_readonly_false)]
            if let Ok(meta) = fs::metadata(&path) {
                let mut perms = meta.permissions();
                if perms.readonly() {
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(&path, perms);
                }
            }
            if fs::remove_file(&path).is_err() {
                return false;
            }
        }
    }
    fs::remove_dir(dir).is_ok()
}

/// Safely removes `dir` if it is a strict descendant of `output_dir`, is not `MUSIC\` itself or
/// a utility bucket, and contains no real files (allowing only Windows `Thumbs.db`/`desktop.ini`).
pub fn remove_empty_genre_dir_if_safe(dir: &Path, output_dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let music_root = output_dir.join(MUSIC_ROOT_FOLDER);
    if paths_refer_to_same_dir(dir, output_dir) || paths_refer_to_same_dir(dir, &music_root) {
        return false;
    }
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name == ".muzjetter_tmp"
        || name.eq_ignore_ascii_case(MUSIC_ROOT_FOLDER)
        || is_utility_bucket_name(name)
    {
        return false;
    }
    let is_descendant = match (fs::canonicalize(dir), fs::canonicalize(output_dir)) {
        (Ok(cd), Ok(co)) => cd.starts_with(&co) && cd != co,
        _ => dir.starts_with(output_dir) && dir != output_dir,
    };
    if !is_descendant {
        return false;
    }
    if dir_contains_only_shell_junk_or_empty_dirs(dir) {
        remove_junk_and_empty_dir_recursive(dir)
    } else {
        false
    }
}

/// Removes all empty (or shell-junk-only) genre folders immediately inside `<output_dir>\MUSIC\`.
pub fn cleanup_empty_genre_folders(output_dir: &Path) -> usize {
    let music_root = output_dir.join(MUSIC_ROOT_FOLDER);
    let Ok(entries) = fs::read_dir(&music_root) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|ft| ft.is_dir())
            && remove_empty_genre_dir_if_safe(&entry.path(), output_dir)
        {
            removed += 1;
        }
    }
    removed
}

/// Manually reassigns multiple tracks in Organizer mode.
pub fn reassign_tracks_genre(
    db: &CatalogDb,
    output_dir: &Path,
    track_ids: &[i64],
    new_genre: &str,
) -> Vec<TrackReassignResult> {
    reassign_tracks_genre_with_mode(
        db,
        Some(output_dir),
        track_ids,
        new_genre,
        LibraryMode::Organizer,
    )
}

/// Manually reassigns multiple tracks at once respecting `LibraryMode`.
pub fn reassign_tracks_genre_with_mode(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    track_ids: &[i64],
    new_genre: &str,
    mode: LibraryMode,
) -> Vec<TrackReassignResult> {
    let mut results = Vec::with_capacity(track_ids.len());
    for &id in track_ids {
        match reassign_track_genre_with_mode(db, output_dir, id, new_genre, mode) {
            Ok(dest) => results.push(TrackReassignResult {
                id,
                success: true,
                new_path: Some(dest),
                error: None,
            }),
            Err(err) => results.push(TrackReassignResult {
                id,
                success: false,
                new_path: None,
                error: Some(err.to_string()),
            }),
        }
    }
    results
}

/// Edits embedded audio tags for `track_ids` strictly in place (never moves or renames files)
/// and syncs SQLite with the written tags.
pub fn edit_tracks_tags(
    db: &CatalogDb,
    track_ids: &[i64],
    patch: &TagEditPatch,
) -> Vec<TrackTagEditResult> {
    let mut results = Vec::with_capacity(track_ids.len());
    let empty_engine = GenreEngine::new(&Default::default());

    for &id in track_ids {
        let res = (|| -> Result<()> {
            let track = db
                .get_track_by_id(id)?
                .ok_or_else(|| anyhow!("Track #{id} not found"))?;
            let path = PathBuf::from(&track.file_path);
            if !path.is_file() {
                return Err(anyhow!("File does not exist on disk: {}", path.display()));
            }

            rewrite_audio_tags(&path, patch)?;

            let new_size = fs::metadata(&path)?.len();
            let new_mtime = file_mtime_epoch(&path);
            let new_hash = compute_blake3(&path).ok();
            let meta = extract_metadata(&path, &empty_engine, MetadataHints::default());

            let (genre, raw_tag_genre, genre_source, status) = match &patch.genre {
                TagFieldEdit::Set(s) if !s.trim().is_empty() => {
                    let g = s.trim().to_string();
                    (g.clone(), Some(g), "Manual".to_string(), TrackStatus::Sorted)
                }
                TagFieldEdit::Set(_) | TagFieldEdit::Clear => (
                    "UNKNOWN".to_string(),
                    None,
                    "Untagged".to_string(),
                    TrackStatus::Unknown,
                ),
                TagFieldEdit::Keep => (
                    track.genre.clone(),
                    meta.raw_genre.or(track.raw_tag_genre),
                    track.genre_source.clone(),
                    track.status,
                ),
            };

            let artist = match &patch.artist {
                TagFieldEdit::Keep => track.artist,
                _ => meta.artist,
            };
            let title = match &patch.title {
                TagFieldEdit::Keep => track.title,
                _ => meta.title,
            };
            let album = match &patch.album {
                TagFieldEdit::Keep => track.album,
                _ => meta.album,
            };
            let bpm = match &patch.bpm {
                TagFieldEdit::Keep => track.bpm,
                _ => meta.bpm,
            };
            let comment = match &patch.comment {
                TagFieldEdit::Keep => track.comment,
                _ => meta.comment,
            };
            let musical_key = match &patch.musical_key {
                TagFieldEdit::Keep => track.musical_key,
                _ => meta.musical_key,
            };

            db.update_track_metadata_in_place(
                id,
                &genre,
                raw_tag_genre.as_deref(),
                &genre_source,
                artist.as_deref(),
                title.as_deref(),
                album.as_deref(),
                bpm,
                comment.as_deref(),
                musical_key.as_deref(),
                status,
                new_size,
                new_mtime,
                new_hash.as_deref(),
            )?;

            let _ = db.log_activity(
                "info",
                "tag_edit_in_place",
                &format!("Edited tags in place for {} (file not moved)", track.file_name),
                Some(&path),
                Some(&path),
                None,
            );
            Ok(())
        })();

        match res {
            Ok(()) => results.push(TrackTagEditResult {
                id,
                success: true,
                error: None,
            }),
            Err(err) => results.push(TrackTagEditResult {
                id,
                success: false,
                error: Some(err.to_string()),
            }),
        }
    }
    results
}

/// Restores loose files moved in the most recent batch back to their original paths.
pub fn undo_last_batch(db: &CatalogDb) -> Result<usize> {
    let tracks = db.last_undoable_batch_tracks()?;
    if tracks.is_empty() {
        return Ok(0);
    }

    let mut restored = 0usize;
    for t in tracks {
        let cur = PathBuf::from(&t.file_path);
        let orig = PathBuf::from(&t.original_path);
        if !cur.exists() || orig.exists() {
            continue;
        }
        if let Some(parent) = orig.parent() {
            fs::create_dir_all(parent)?;
        }
        safe_move_file(&cur, &orig, t.file_size, t.blake3_hash.as_deref())?;
        db.delete_track_by_id(t.id)?;
        let _ = db.log_activity(
            "info",
            "undo_move",
            &format!("Restored {} to original location", t.file_name),
            Some(&cur),
            Some(&orig),
            Some(&t.batch_id),
        );
        restored += 1;
    }

    Ok(restored)
}

/// Verifies every track and pending ZIP in SQLite against disk, removes references whose files
/// were deleted outside the app, and indexes any audio files in `output_dir`.
pub fn rescan_library_database(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    genre_engine: &GenreEngine,
    log_even_if_unchanged: bool,
) -> Result<DbRescanSummary> {
    rescan_library_database_with_mode(
        db,
        output_dir,
        LibraryMode::Organizer,
        genre_engine,
        log_even_if_unchanged,
        |_, _, _| {},
    )
}

/// Mode-aware database rescan:
/// - `Organizer`: syncs `<output_dir>` folders into SQLite.
/// - `InPlaceTagger`: scans DJ library read-only via `sync_in_place_library` with live progress.
pub fn rescan_library_database_with_mode<F>(
    db: &CatalogDb,
    output_dir: Option<&Path>,
    mode: LibraryMode,
    genre_engine: &GenreEngine,
    log_even_if_unchanged: bool,
    mut on_progress: F,
) -> Result<DbRescanSummary>
where
    F: FnMut(u64, u64, &str),
{
    if let Some(dir) = output_dir {
        if !dir.exists() {
            return Err(anyhow!(
                "Library folder is not accessible: {}",
                dir.display()
            ));
        }
    }

    let (checked_tracks, removed_tracks, removed_pending_zips) = db.prune_missing_references()?;
    let added_tracks = if let Some(dir) = output_dir {
        match mode {
            LibraryMode::Organizer => sync_existing_output_library(dir, genre_engine, db)?,
            LibraryMode::InPlaceTagger => {
                sync_in_place_library(dir, genre_engine, db, &mut on_progress)?
            }
        }
    } else {
        0
    };

    if let Ok(missing) = db.list_tracks_missing_bpm_or_duration() {
        for (id, file_path, existing_bpm, existing_dur) in missing {
            let p = Path::new(&file_path);
            if !p.is_file() {
                continue;
            }
            let meta = extract_metadata(p, genre_engine, MetadataHints::default());
            let new_bpm = existing_bpm.or(meta.bpm);
            let new_dur = existing_dur.or(meta.duration_secs);
            let gained_bpm = existing_bpm.is_none() && new_bpm.is_some();
            let gained_dur = existing_dur.is_none() && new_dur.is_some();
            if gained_bpm || gained_dur {
                let _ = db.update_track_bpm_and_duration(id, new_bpm, new_dur);
            }
        }
    }

    let summary = DbRescanSummary {
        checked_tracks,
        removed_tracks,
        removed_pending_zips,
        added_tracks,
    };

    if log_even_if_unchanged
        || removed_tracks > 0
        || removed_pending_zips > 0
        || added_tracks > 0
    {
        let msg = format!(
            "Database rescan checked {} track(s): removed {} missing track(s), {} missing pending ZIP(s), added {} track(s)",
            checked_tracks, removed_tracks, removed_pending_zips, added_tracks
        );
        let _ = db.log_activity("info", "db_rescan", &msg, output_dir, None, None);
    }

    Ok(summary)
}

/// Moves legacy root-level genre folders under `<output_dir>\MUSIC\<Genre>\` while leaving
/// utility buckets (`AI_GENERATED`, `APPS`, `DUPES`, `ERRORED`, `LOOPS`, `SAMPLEPACKS`, `SETS`, `UNKNOWN`)
/// at the root of `output_dir`, updating SQLite track paths to match.
pub fn tidy_output_folders_into_music(
    db: &CatalogDb,
    output_dir: &Path,
) -> Result<TidyFoldersSummary> {
    if !output_dir.exists() {
        return Err(anyhow!(
            "Output folder does not exist: {}",
            output_dir.display()
        ));
    }

    let music_root = output_dir.join(MUSIC_ROOT_FOLDER);
    fs::create_dir_all(&music_root)?;

    let mut legacy_dirs: Vec<PathBuf> = fs::read_dir(output_dir)?
        .filter_map(|res| res.ok())
        .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            !name.is_empty()
                && name != ".muzjetter_tmp"
                && !name.eq_ignore_ascii_case(MUSIC_ROOT_FOLDER)
                && !is_utility_bucket_name(name)
        })
        .collect();
    legacy_dirs.sort();

    let mut summary = TidyFoldersSummary::default();

    for src_dir in legacy_dirs {
        let Some(folder_name) = src_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let dest_dir = music_root.join(folder_name);

        if !dest_dir.exists() {
            match fs::rename(&src_dir, &dest_dir) {
                Ok(()) => {
                    let moved_files = walkdir::WalkDir::new(&dest_dir)
                        .follow_links(false)
                        .into_iter()
                        .filter_map(|e| e.ok())
                        .filter(|e| e.file_type().is_file())
                        .count();
                    let db_updated = db
                        .update_track_paths_for_moved_dir(&src_dir, &dest_dir)
                        .unwrap_or(0);
                    summary.folders_moved += 1;
                    summary.files_moved += moved_files;
                    summary.db_rows_updated += db_updated;
                    continue;
                }
                Err(rename_err) => {
                    // Fall through to recursive file-by-file merge if direct directory rename failed.
                    let _ = rename_err;
                }
            }
        }

        // Merge directory contents file-by-file into existing `MUSIC\<folder_name>\`
        fs::create_dir_all(&dest_dir)?;
        let files: Vec<PathBuf> = walkdir::WalkDir::new(&src_dir)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| e.path().to_path_buf())
            .collect();

        let mut any_error = false;
        for src_file in files {
            let rel = src_file.strip_prefix(&src_dir).unwrap_or(&src_file);
            let target_parent = match rel.parent() {
                Some(p) if !p.as_os_str().is_empty() => dest_dir.join(p),
                _ => dest_dir.clone(),
            };
            if let Err(err) = fs::create_dir_all(&target_parent) {
                any_error = true;
                summary
                    .errors
                    .push(format!("Failed creating {}: {err}", target_parent.display()));
                continue;
            }
            let file_name = src_file
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file");
            let dest_file = unique_destination_path(&target_parent, file_name, false);
            let fsize = fs::metadata(&src_file).map(|m| m.len()).unwrap_or(0);
            match safe_move_file(&src_file, &dest_file, fsize, None) {
                Ok(()) => {
                    let db_updated = db
                        .update_track_path_by_old_path(&src_file, &dest_file)
                        .unwrap_or(0);
                    summary.files_moved += 1;
                    summary.db_rows_updated += db_updated;
                }
                Err(err) => {
                    any_error = true;
                    summary
                        .errors
                        .push(format!("Failed moving {}: {err}", src_file.display()));
                }
            }
        }
        if !any_error {
            remove_empty_dirs_recursive(&src_dir);
            summary.folders_moved += 1;
        }
    }

    let _ = db.log_activity(
        "info",
        "tidy_folders",
        &format!(
            "Moved {} genre folder(s) ({} file(s), {} DB record(s) updated) into MUSIC\\",
            summary.folders_moved, summary.files_moved, summary.db_rows_updated
        ),
        Some(output_dir),
        Some(&music_root),
        None,
    );

    Ok(summary)
}

fn remove_empty_dirs_recursive(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                remove_empty_dirs_recursive(&p);
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

fn sanitize_temp_filename(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect()
}
