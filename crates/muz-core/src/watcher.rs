use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use notify_debouncer_mini::notify::RecursiveMode;
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tracing::{error, info, warn};

use crate::ai_detect::{
    download_ai_detector_model, is_ai_detector_model_installed, move_tracks_to_ai_folder,
    run_ai_detection_scan, tag_tracks_as_ai_in_place, FakeprintOnnxAnalyzer,
};
use crate::config::{AppConfig, CURRENT_DISCLAIMER_VERSION};
use crate::db::CatalogDb;
use crate::disk::check_disk_status;
use crate::events::{EngineCommand, EngineEvent, TaskKind, TaskProgress};
use crate::genre::GenreEngine;
use crate::organizer::{
    cleanup_empty_genre_folders, delete_pending_zips, delete_tracks, dismiss_ambiguous_zip,
    edit_tracks_tags, keep_pending_zips, merge_genre_folder_with_progress,
    reassign_track_genre_with_mode, reassign_tracks_genre_with_mode,
    rescan_library_database_with_mode, resolve_ambiguous_zip, run_processing_pass,
    tidy_output_folders_into_music, undo_last_batch,
};
use crate::playlist::export_playlist;
use crate::regene::{
    apply_approved_regene_proposals_with_mode, download_effnet_model, is_model_installed,
    run_regene_analysis, DiscogsEffNetAnalyzer,
};
use crate::scanner::AudioFormat;
use crate::sonic_map::run_sonic_map_build;
use crate::stability::{FileStability, StabilityTracker};
use crate::updater::{
    check_latest_release, download_and_install_update, UpdateInfo, CURRENT_APP_VERSION,
};

fn run_download_regene_model_blocking(
    cancel: &AtomicBool,
    tx: &UnboundedSender<EngineEvent>,
    rp: &Arc<dyn Fn() + Send + Sync>,
    db: &CatalogDb,
) -> Result<(), String> {
    let mut last_pct = 0u64;
    let out = download_effnet_model(cancel, |done, total, label| {
        let pct = (done * 100).checked_div(total).unwrap_or(0);
        if pct != last_pct || done == total {
            last_pct = pct;
            let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::DownloadingModel,
                completed: done,
                total,
                current_item: label.to_string(),
                detail: if total > 0 {
                    format!(
                        "{:.1} / {:.1} MB",
                        done as f64 / (1024.0 * 1024.0),
                        total as f64 / (1024.0 * 1024.0)
                    )
                } else {
                    format!("{:.1} MB downloaded", done as f64 / (1024.0 * 1024.0))
                },
            }));
            (rp)();
        }
    });
    let _ = tx.send(EngineEvent::TaskCleared(TaskKind::DownloadingModel));
    let _ = tx.send(EngineEvent::ReGenreModelStatusChanged {
        installed: is_model_installed(),
    });
    match out {
        Ok(()) => {
            let _ = db.log_activity(
                "info",
                "regene_model_downloaded",
                "Downloaded Discogs-EffNet400 ONNX audio genre model",
                None,
                None,
                None,
            );
            let _ = tx.send(EngineEvent::CatalogChanged);
            Ok(())
        }
        Err(err) => Err(format!("Model download failed: {err}")),
    }
}

fn run_download_ai_model_blocking(
    cancel: &AtomicBool,
    tx: &UnboundedSender<EngineEvent>,
    rp: &Arc<dyn Fn() + Send + Sync>,
    db: &CatalogDb,
) -> Result<(), String> {
    let mut last_pct = 0u64;
    let out = download_ai_detector_model(cancel, |done, total, label| {
        let pct = (done * 100).checked_div(total).unwrap_or(0);
        if pct != last_pct || done == total {
            last_pct = pct;
            let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::DownloadingAiModel,
                completed: done,
                total,
                current_item: label.to_string(),
                detail: if total > 0 {
                    format!(
                        "{:.1} / {:.1} KB",
                        done as f64 / 1024.0,
                        total as f64 / 1024.0
                    )
                } else {
                    format!("{:.1} KB downloaded", done as f64 / 1024.0)
                },
            }));
            (rp)();
        }
    });
    let _ = tx.send(EngineEvent::TaskCleared(TaskKind::DownloadingAiModel));
    let _ = tx.send(EngineEvent::AiDetectorModelStatusChanged {
        installed: is_ai_detector_model_installed(),
    });
    match out {
        Ok(()) => {
            let _ = db.log_activity(
                "info",
                "ai_model_downloaded",
                "Downloaded AI Music Detector ONNX model (lofcz/ai-music-detector)",
                None,
                None,
                None,
            );
            let _ = tx.send(EngineEvent::CatalogChanged);
            Ok(())
        }
        Err(err) => Err(format!("AI Detector model download failed: {err}")),
    }
}

fn run_install_update_blocking(
    info: &UpdateInfo,
    cancel: &AtomicBool,
    tx: &UnboundedSender<EngineEvent>,
    rp: &Arc<dyn Fn() + Send + Sync>,
) -> anyhow::Result<PathBuf> {
    let mut last_pct = 0u64;
    let res = download_and_install_update(info, cancel, |done, total, label| {
        let pct = (done * 100).checked_div(total).unwrap_or(0);
        if pct != last_pct || (total > 0 && done == total) {
            last_pct = pct;
            let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::DownloadingUpdate,
                completed: done,
                total,
                current_item: label.to_string(),
                detail: if total > 0 {
                    format!(
                        "{:.1} / {:.1} MB",
                        done as f64 / (1024.0 * 1024.0),
                        total as f64 / (1024.0 * 1024.0)
                    )
                } else {
                    format!("{:.1} MB downloaded", done as f64 / (1024.0 * 1024.0))
                },
            }));
            (rp)();
        }
    });
    let _ = tx.send(EngineEvent::TaskCleared(TaskKind::DownloadingUpdate));
    res
}

/// Handle used by the GUI to send commands and receive live events from the background engine.
pub struct EngineHandle {
    cmd_tx: UnboundedSender<EngineCommand>,
    event_rx: UnboundedReceiver<EngineEvent>,
    cancel_flag: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl EngineHandle {
    pub fn spawn<R>(initial_config: AppConfig, db: CatalogDb, on_repaint: R) -> Self
    where
        R: Fn() + Send + Sync + 'static,
    {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let repaint = Arc::new(on_repaint);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let loop_cancel = cancel_flag.clone();

        let thread = std::thread::Builder::new()
            .name("muz-engine".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("Failed to create Tokio runtime");

                rt.block_on(run_engine_loop(
                    initial_config,
                    db,
                    cmd_rx,
                    event_tx,
                    repaint,
                    loop_cancel,
                ));

                // Bound waiting on any background blocking tasks during app exit.
                rt.shutdown_timeout(Duration::from_secs(2));
            })
            .expect("Failed to spawn engine thread");

        Self {
            cmd_tx,
            event_rx,
            cancel_flag,
            thread: Some(thread),
        }
    }

    pub fn send(&self, cmd: EngineCommand) {
        if matches!(cmd, EngineCommand::CancelCurrentPass | EngineCommand::Shutdown) {
            self.cancel_flag.store(true, Ordering::Relaxed);
        }
        let _ = self.cmd_tx.send(cmd);
    }

    /// Signals background work to stop and waits up to `wait_timeout` for the engine thread to exit.
    pub fn shutdown(&mut self, wait_timeout: Duration) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
        if let Some(handle) = self.thread.take() {
            let start = std::time::Instant::now();
            while !handle.is_finished() && start.elapsed() < wait_timeout {
                std::thread::sleep(Duration::from_millis(20));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
    }

    pub fn try_recv_event(&mut self) -> Option<EngineEvent> {
        self.event_rx.try_recv().ok()
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
    }
}

struct ActiveWatcher {
    _debouncer: Debouncer<notify_debouncer_mini::notify::RecommendedWatcher>,
}

async fn run_engine_loop(
    mut config: AppConfig,
    db: CatalogDb,
    mut cmd_rx: UnboundedReceiver<EngineCommand>,
    event_tx: UnboundedSender<EngineEvent>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    cancel_flag: Arc<AtomicBool>,
) {
    let emit = |evt: EngineEvent| {
        let _ = event_tx.send(evt);
        (repaint)();
    };

    emit(EngineEvent::EngineStarted);
    emit_disk_status(&config, &emit);

    let (fs_tx, mut fs_rx) = mpsc::unbounded_channel::<Vec<PathBuf>>();
    let mut active_watcher: Option<ActiveWatcher> = setup_watcher(&config, fs_tx.clone());

    let mut stability = StabilityTracker::new();
    let mut pending_watch_files: Vec<PathBuf> = Vec::new();
    let rescan_in_progress = Arc::new(AtomicBool::new(false));
    let mut seconds_until_scan = config.scan_interval_secs.max(10);
    let mut catchup_pending = should_run_catchup_scan(&config);

    // Automatically verify database references against disk on app startup
    spawn_db_rescan(
        &config,
        &db,
        &event_tx,
        &repaint,
        &rescan_in_progress,
        false,
    );

    let mut tick_1s = tokio::time::interval(Duration::from_secs(1));
    tick_1s.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut disk_tick_counter = 0u64;

    loop {
        tokio::select! {
            cmd_opt = cmd_rx.recv() => {
                let Some(cmd) = cmd_opt else {
                    cancel_flag.store(true, Ordering::Relaxed);
                    break;
                };
                match cmd {
                    EngineCommand::Shutdown => {
                        cancel_flag.store(true, Ordering::Relaxed);
                        break;
                    }
                    EngineCommand::CancelCurrentPass => {
                        cancel_flag.store(true, Ordering::Relaxed);
                    }
                    EngineCommand::RefreshDiskStatus => {
                        emit_disk_status(&config, &emit);
                    }
                    EngineCommand::UpdateConfig(new_cfg) => {
                        let watch_changed = new_cfg.watch_dir != config.watch_dir
                            || new_cfg.instant_watch_enabled != config.instant_watch_enabled
                            || new_cfg.library_mode != config.library_mode
                            || new_cfg.disclaimer_accepted_version
                                != config.disclaimer_accepted_version;
                        let auto_watch_just_enabled = !new_cfg.is_in_place_mode()
                            && !config.instant_watch_enabled
                            && new_cfg.instant_watch_enabled;
                        let output_changed = new_cfg.output_dir != config.output_dir
                            || new_cfg.library_mode != config.library_mode;
                        let interval_changed = new_cfg.scan_interval_secs != config.scan_interval_secs;
                        config = new_cfg;
                        if let Err(err) = config.save() {
                            emit(EngineEvent::Error(format!("Failed to save config: {err}")));
                        }
                        if watch_changed {
                            pending_watch_files.clear();
                            active_watcher = setup_watcher(&config, fs_tx.clone());
                        }
                        if output_changed && config.output_dir.is_some() {
                            spawn_db_rescan(
                                &config,
                                &db,
                                &event_tx,
                                &repaint,
                                &rescan_in_progress,
                                false,
                            );
                        }
                        if interval_changed && config.scan_interval_secs > 0 {
                            seconds_until_scan = config.scan_interval_secs.max(10);
                        }
                        if auto_watch_just_enabled && should_run_catchup_scan(&config) {
                            cancel_flag.store(false, Ordering::Relaxed);
                            run_pass_in_blocking(&config, &db, &mut stability, &cancel_flag, None, &event_tx, &repaint).await;
                            emit_disk_status(&config, &emit);
                            if config.scan_interval_secs > 0 {
                                seconds_until_scan = config.scan_interval_secs.max(10);
                            }
                        } else {
                            emit_disk_status(&config, &emit);
                        }
                        emit(EngineEvent::CountdownTick {
                            seconds_remaining: seconds_until_scan,
                            auto_scan_enabled: should_run_safety_sweep(&config),
                        });
                    }
                    EngineCommand::SwitchLibrary {
                        new_config,
                        db_path,
                        reset_db,
                        rescan_after,
                    } => {
                        if let Err(err) = db.switch_to_file(&db_path) {
                            emit(EngineEvent::Error(format!(
                                "Failed to switch library database: {err}"
                            )));
                            continue;
                        }
                        if reset_db {
                            if let Err(err) = db.clear_all_library_tables() {
                                emit(EngineEvent::Error(format!(
                                    "Failed to reset library database: {err}"
                                )));
                            }
                        }
                        let watch_changed = new_config.watch_dir != config.watch_dir
                            || new_config.instant_watch_enabled != config.instant_watch_enabled
                            || new_config.library_mode != config.library_mode;
                        config = new_config;
                        if let Err(err) = config.save() {
                            emit(EngineEvent::Error(format!("Failed to save config: {err}")));
                        }
                        if watch_changed {
                            pending_watch_files.clear();
                            active_watcher = setup_watcher(&config, fs_tx.clone());
                        }
                        stability = StabilityTracker::new();
                        emit(EngineEvent::CatalogChanged);
                        emit_disk_status(&config, &emit);
                        if rescan_after && config.output_dir.is_some() {
                            spawn_db_rescan(
                                &config,
                                &db,
                                &event_tx,
                                &repaint,
                                &rescan_in_progress,
                                true,
                            );
                        }
                    }
                    EngineCommand::ScanNow { dry_run_override } => {
                        if config.disclaimer_accepted_version < CURRENT_DISCLAIMER_VERSION {
                            emit(EngineEvent::Error(
                                "Please accept the First-Run Safety Agreement before scanning."
                                    .to_string(),
                            ));
                            continue;
                        }
                        if config.is_in_place_mode() {
                            spawn_db_rescan(
                                &config,
                                &db,
                                &event_tx,
                                &repaint,
                                &rescan_in_progress,
                                true,
                            );
                            continue;
                        }
                        cancel_flag.store(false, Ordering::Relaxed);
                        let summary_opt = run_pass_in_blocking(
                            &config,
                            &db,
                            &mut stability,
                            &cancel_flag,
                            dry_run_override,
                            &event_tx,
                            &repaint,
                        )
                        .await;
                        emit_disk_status(&config, &emit);
                        let effective_dry_run = dry_run_override.unwrap_or(config.dry_run);
                        if !effective_dry_run
                            && summary_opt.is_some_and(|s| s.waiting_on_downloads > 0)
                        {
                            for p in stability.pending_paths() {
                                if !pending_watch_files.contains(&p) {
                                    pending_watch_files.push(p);
                                }
                            }
                        }
                        seconds_until_scan = config.scan_interval_secs.max(10);
                    }
                    EngineCommand::RescanDatabase => {
                        spawn_db_rescan(
                            &config,
                            &db,
                            &event_tx,
                            &repaint,
                            &rescan_in_progress,
                            true,
                        );
                    }
                    EngineCommand::DeletePendingZips { ids, permanent } => {
                        let results = delete_pending_zips(&db, &ids, permanent);
                        for r in results {
                            if !r.success {
                                if let Some(err) = r.error {
                                    emit(EngineEvent::Error(format!("Delete ZIP failed ({}): {err}", r.zip_path)));
                                }
                            }
                        }
                        emit(EngineEvent::CatalogChanged);
                        emit_disk_status(&config, &emit);
                    }
                    EngineCommand::KeepPendingZips { ids } => {
                        if let Err(err) = keep_pending_zips(&db, &ids) {
                            emit(EngineEvent::Error(format!("Keep ZIP failed: {err}")));
                        }
                        emit(EngineEvent::CatalogChanged);
                    }
                    EngineCommand::ResolveAmbiguousZip { id, chosen_kind } => {
                        let cfg = config.clone();
                        let db_clone = db.clone();
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        cancel.store(false, Ordering::Relaxed);
                        let res = tokio::task::spawn_blocking(move || {
                            resolve_ambiguous_zip(id, chosen_kind, &cfg, &db_clone, &cancel, |evt| {
                                let _ = tx.send(evt);
                                (rp)();
                            })
                        })
                        .await;
                        match res {
                            Ok(Ok(())) => {
                                emit(EngineEvent::CatalogChanged);
                                emit_disk_status(&config, &emit);
                            }
                            Ok(Err(err)) => {
                                emit(EngineEvent::Error(format!("Resolve ZIP failed: {err}")));
                            }
                            Err(err) => {
                                emit(EngineEvent::Error(format!("Resolve ZIP task failed: {err}")));
                            }
                        }
                    }
                    EngineCommand::DismissAmbiguousZip { id } => {
                        if let Err(err) = dismiss_ambiguous_zip(&db, id) {
                            emit(EngineEvent::Error(format!("Dismiss ZIP failed: {err}")));
                        }
                        emit(EngineEvent::CatalogChanged);
                    }
                    EngineCommand::DeleteTracks { ids, permanent } => {
                        let results = delete_tracks(&db, &ids, permanent);
                        for r in results {
                            if !r.success {
                                if let Some(err) = r.error {
                                    emit(EngineEvent::Error(format!(
                                        "Delete track failed ({}): {err}",
                                        r.file_path
                                    )));
                                }
                            }
                        }
                        emit(EngineEvent::CatalogChanged);
                        emit_disk_status(&config, &emit);
                    }
                    EngineCommand::ReassignTrackGenre { track_id, new_genre } => {
                        let in_place = config.is_in_place_mode();
                        if !in_place && config.output_dir.is_none() {
                            emit(EngineEvent::Error("Output folder is not configured".to_string()));
                        } else {
                            match reassign_track_genre_with_mode(
                                &db,
                                config.output_dir.as_deref(),
                                track_id,
                                &new_genre,
                                config.library_mode,
                            ) {
                                Ok(_) => {
                                    emit(EngineEvent::TagEditFinished {
                                        updated: 1,
                                        failed: 0,
                                        in_place,
                                    });
                                    emit(EngineEvent::CatalogChanged);
                                }
                                Err(err) => emit(EngineEvent::Error(format!(
                                    "Reassign genre failed: {err}"
                                ))),
                            }
                        }
                    }
                    EngineCommand::ReassignTracksGenre {
                        track_ids,
                        new_genre,
                    } => {
                        let in_place = config.is_in_place_mode();
                        if !in_place && config.output_dir.is_none() {
                            emit(EngineEvent::Error("Output folder is not configured".to_string()));
                        } else {
                            let results = reassign_tracks_genre_with_mode(
                                &db,
                                config.output_dir.as_deref(),
                                &track_ids,
                                &new_genre,
                                config.library_mode,
                            );
                            let mut updated = 0usize;
                            let mut failed = 0usize;
                            for r in results {
                                if r.success {
                                    updated += 1;
                                } else {
                                    failed += 1;
                                    if let Some(err) = r.error {
                                        emit(EngineEvent::Error(format!(
                                            "Reassign genre failed (track #{}): {err}",
                                            r.id
                                        )));
                                    }
                                }
                            }
                            emit(EngineEvent::TagEditFinished {
                                updated,
                                failed,
                                in_place,
                            });
                            emit(EngineEvent::CatalogChanged);
                        }
                    }
                    EngineCommand::MergeGenreFolder {
                        source_genre,
                        target_genre,
                        write_tags,
                    } => {
                        let in_place = config.is_in_place_mode();
                        if !in_place && config.output_dir.is_none() {
                            emit(EngineEvent::Error("Output folder is not configured".to_string()));
                        } else {
                            cancel_flag.store(false, Ordering::Relaxed);
                            let db_clone = db.clone();
                            let out_clone = config.output_dir.clone();
                            let mode = config.library_mode;
                            let cancel = cancel_flag.clone();
                            let tx = event_tx.clone();
                            let rp = repaint.clone();
                            let src_lbl = source_genre.clone();
                            let dst_lbl = target_genre.clone();
                            let res = tokio::task::spawn_blocking(move || {
                                merge_genre_folder_with_progress(
                                    &db_clone,
                                    out_clone.as_deref(),
                                    &source_genre,
                                    &target_genre,
                                    mode,
                                    write_tags,
                                    Some(&cancel),
                                    |completed, total, item| {
                                        let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                                            kind: TaskKind::MergingGenreFolders,
                                            completed,
                                            total,
                                            current_item: item.to_string(),
                                            detail: format!("Merging \"{src_lbl}\" -> \"{dst_lbl}\""),
                                        }));
                                        (rp)();
                                    },
                                )
                            })
                            .await;
                            emit(EngineEvent::TaskCleared(TaskKind::MergingGenreFolders));
                            match res {
                                Ok(Ok(summary)) => {
                                    emit(EngineEvent::GenreFolderMerged(summary));
                                    emit(EngineEvent::CatalogChanged);
                                    emit_disk_status(&config, &emit);
                                }
                                Ok(Err(err)) => {
                                    emit(EngineEvent::Error(format!(
                                        "Merge genre folder failed: {err}"
                                    )));
                                }
                                Err(err) => {
                                    emit(EngineEvent::Error(format!(
                                        "Merge genre folder task panicked: {err}"
                                    )));
                                }
                            }
                        }
                    }
                    EngineCommand::CleanupEmptyGenreFolders => {
                        if config.is_in_place_mode() {
                            emit(EngineEvent::EmptyGenreFoldersCleaned { removed_count: 0 });
                        } else if let Some(ref out_dir) = config.output_dir {
                            let removed_count = cleanup_empty_genre_folders(out_dir);
                            if removed_count > 0 {
                                let _ = db.log_activity(
                                    "info",
                                    "cleanup_empty_folders",
                                    &format!(
                                        "Removed {removed_count} empty genre folder(s) from MUSIC\\"
                                    ),
                                    None,
                                    Some(out_dir),
                                    None,
                                );
                            }
                            emit(EngineEvent::EmptyGenreFoldersCleaned { removed_count });
                            emit(EngineEvent::CatalogChanged);
                        } else {
                            emit(EngineEvent::Error("Output folder is not configured".to_string()));
                        }
                    }
                    EngineCommand::UndoLastBatch => {
                        match undo_last_batch(&db) {
                            Ok(n) => {
                                info!("Undid last batch ({n} tracks restored)");
                                emit(EngineEvent::CatalogChanged);
                            }
                            Err(err) => emit(EngineEvent::Error(format!("Undo failed: {err}"))),
                        }
                    }
                    EngineCommand::ClearScanHistory { watch_dir } => {
                        match db.clear_scanned_history_for_root(&watch_dir) {
                            Ok(cleared) => {
                                let _ = db.log_activity(
                                    "info",
                                    "scan_history_cleared",
                                    &format!(
                                        "Cleared scan history ({cleared} entry/entries) for {}",
                                        watch_dir.display()
                                    ),
                                    Some(&watch_dir),
                                    None,
                                    None,
                                );
                                emit(EngineEvent::CatalogChanged);
                            }
                            Err(err) => emit(EngineEvent::Error(format!(
                                "Failed to clear scan history: {err}"
                            ))),
                        }
                    }
                    EngineCommand::DownloadReGenreModel => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        let db_log = db.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                if let Err(msg) =
                                    run_download_regene_model_blocking(&cancel, &tx, &rp, &db_log)
                                {
                                    let _ = tx.send(EngineEvent::Error(msg));
                                }
                                (rp)();
                            })
                            .await;
                            if let Err(err) = res {
                                error!("Model download task failed: {err}");
                            }
                        });
                    }
                    EngineCommand::RunReGenreAnalysis {
                        scope,
                        min_confidence,
                        force_reanalyze,
                    } => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        let db_clone = db.clone();
                        let aliases = config.genre_aliases.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                let genre_engine = GenreEngine::new(&aliases);
                                let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                                    kind: TaskKind::AnalyzingAudio,
                                    completed: 0,
                                    total: 0,
                                    current_item: "Loading Discogs-EffNet400 ONNX model…".to_string(),
                                    detail: "Initializing pure-Rust neural audio classifier".to_string(),
                                }));
                                (rp)();

                                match DiscogsEffNetAnalyzer::load_default(genre_engine.clone()) {
                                    Ok(analyzer) => {
                                        if let Err(err) = run_regene_analysis(
                                            &analyzer,
                                            &db_clone,
                                            &genre_engine,
                                            scope,
                                            min_confidence,
                                            force_reanalyze,
                                            &cancel,
                                            |evt| {
                                                let _ = tx.send(evt);
                                                (rp)();
                                            },
                                        ) {
                                            let _ = tx.send(EngineEvent::TaskCleared(
                                                TaskKind::AnalyzingAudio,
                                            ));
                                            let _ = tx.send(EngineEvent::Error(format!(
                                                "Re-genre analysis failed: {err}"
                                            )));
                                            (rp)();
                                        }
                                    }
                                    Err(err) => {
                                        let _ = tx.send(EngineEvent::TaskCleared(
                                            TaskKind::AnalyzingAudio,
                                        ));
                                        let _ = tx.send(EngineEvent::Error(format!(
                                            "Could not load AI model: {err}"
                                        )));
                                        (rp)();
                                    }
                                }
                            })
                            .await;
                            if let Err(err) = res {
                                error!("Re-genre analysis task panicked: {err}");
                            }
                        });
                    }
                    EngineCommand::DownloadAiDetectorModel => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        let db_log = db.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                if let Err(msg) =
                                    run_download_ai_model_blocking(&cancel, &tx, &rp, &db_log)
                                {
                                    let _ = tx.send(EngineEvent::Error(msg));
                                }
                                (rp)();
                            })
                            .await;
                            if let Err(err) = res {
                                error!("AI Detector model download task failed: {err}");
                            }
                        });
                    }
                    EngineCommand::DownloadAllModels => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        let db_log = db.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                let mut first_err: Option<String> = None;
                                if !is_model_installed() {
                                    if let Err(msg) = run_download_regene_model_blocking(
                                        &cancel,
                                        &tx,
                                        &rp,
                                        &db_log,
                                    ) {
                                        first_err = Some(msg);
                                    }
                                }
                                if first_err.is_none()
                                    && !cancel.load(Ordering::Relaxed)
                                    && !is_ai_detector_model_installed()
                                {
                                    if let Err(msg) =
                                        run_download_ai_model_blocking(&cancel, &tx, &rp, &db_log)
                                    {
                                        first_err = Some(msg);
                                    }
                                }
                                let _ = tx.send(EngineEvent::AllModelsDownloadFinished {
                                    regene_installed: is_model_installed(),
                                    ai_installed: is_ai_detector_model_installed(),
                                    error: first_err,
                                });
                                (rp)();
                            })
                            .await;
                            if let Err(err) = res {
                                error!("All-models setup download task failed: {err}");
                            }
                        });
                    }
                    EngineCommand::CheckForUpdates { manual } => {
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                let outcome = check_latest_release(CURRENT_APP_VERSION)
                                    .map_err(|e| format!("{e:#}"));
                                let _ = tx.send(EngineEvent::UpdateCheckFinished { manual, outcome });
                                (rp)();
                            })
                            .await;
                            if let Err(err) = res {
                                error!("Update check task failed: {err}");
                            }
                        });
                    }
                    EngineCommand::InstallUpdate(info) => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                let version = info.latest_version.clone();
                                match run_install_update_blocking(&info, &cancel, &tx, &rp) {
                                    Ok(exe_path) => {
                                        let _ = tx.send(EngineEvent::UpdateInstalledRestartRequired {
                                            exe_path,
                                            version,
                                        });
                                    }
                                    Err(err) => {
                                        let _ = tx.send(EngineEvent::UpdateInstallFailed(format!(
                                            "{err:#}"
                                        )));
                                    }
                                }
                                (rp)();
                            })
                            .await;
                            if let Err(err) = res {
                                error!("Self-update task failed: {err}");
                            }
                        });
                    }
                    EngineCommand::RunSonicMapAnalysis {
                        force_reanalyze,
                        use_neural_fusion,
                    } => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        let db_clone = db.clone();
                        let hide_loops = config.hide_loops_in_library;
                        let aliases = config.genre_aliases.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                if let Err(err) = run_sonic_map_build(
                                    &db_clone,
                                    hide_loops,
                                    force_reanalyze,
                                    use_neural_fusion,
                                    &aliases,
                                    &cancel,
                                    |evt| {
                                        let _ = tx.send(evt);
                                        (rp)();
                                    },
                                ) {
                                    let _ = tx.send(EngineEvent::TaskCleared(
                                        TaskKind::AnalyzingSonicMap,
                                    ));
                                    let _ = tx.send(EngineEvent::Error(format!(
                                        "Sonic Map build failed: {err}"
                                    )));
                                    (rp)();
                                }
                            })
                            .await;
                            if let Err(err) = res {
                                error!("Sonic Map task panicked: {err}");
                            }
                        });
                    }
                    EngineCommand::RunAiDetection { scope, force_rescan } => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        let cancel = cancel_flag.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        let db_clone = db.clone();
                        let hide_loops = config.hide_loops_in_library;
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                                    kind: TaskKind::DetectingAi,
                                    completed: 0,
                                    total: 0,
                                    current_item: "Loading AI Detector ONNX model…".to_string(),
                                    detail: "Initializing pure-Rust fakeprint detector".to_string(),
                                }));
                                (rp)();

                                match FakeprintOnnxAnalyzer::load_default() {
                                    Ok(analyzer) => {
                                        match run_ai_detection_scan(
                                            &db_clone,
                                            &analyzer,
                                            &scope,
                                            force_rescan,
                                            hide_loops,
                                            &cancel,
                                            |evt| {
                                                let _ = tx.send(evt);
                                                (rp)();
                                            },
                                        ) {
                                            Ok(summary) => {
                                                let _ = tx.send(EngineEvent::CatalogChanged);
                                                let _ = tx.send(EngineEvent::AiDetectionFinished(summary));
                                                (rp)();
                                            }
                                            Err(err) => {
                                                let _ = tx.send(EngineEvent::TaskCleared(
                                                    TaskKind::DetectingAi,
                                                ));
                                                let _ = tx.send(EngineEvent::Error(format!(
                                                    "AI detection scan failed: {err}"
                                                )));
                                                (rp)();
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        let _ = tx.send(EngineEvent::TaskCleared(
                                            TaskKind::DetectingAi,
                                        ));
                                        let _ = tx.send(EngineEvent::Error(format!(
                                            "Could not load AI Detector model: {err}"
                                        )));
                                        (rp)();
                                    }
                                }
                            })
                            .await;
                            if let Err(err) = res {
                                error!("AI detection task panicked: {err}");
                            }
                        });
                    }
                    EngineCommand::IgnoreAiDetections { track_ids } => {
                        match db.ignore_ai_detections(&track_ids) {
                            Ok(updated) => {
                                let _ = db.log_activity(
                                    "info",
                                    "ai_ignored",
                                    &format!("Ignored AI flag on {updated} track(s)"),
                                    None,
                                    None,
                                    None,
                                );
                                emit(EngineEvent::CatalogChanged);
                            }
                            Err(err) => emit(EngineEvent::Error(format!(
                                "Failed to ignore AI detections: {err}"
                            ))),
                        }
                    }
                    EngineCommand::MoveTracksToAiFolder { track_ids } => {
                        if config.is_in_place_mode() {
                            emit(EngineEvent::Error(
                                "Moving tracks to AI_GENERATED is disabled in DJ Tag-Only Mode (use Tag Comment [AI?] instead)"
                                    .to_string(),
                            ));
                        } else if let Some(ref out_dir) = config.output_dir {
                            let results = move_tracks_to_ai_folder(&db, out_dir, &track_ids);
                            for r in results {
                                if !r.success {
                                    if let Some(err) = r.error {
                                        emit(EngineEvent::Error(format!(
                                            "Move to AI_GENERATED failed (track #{}): {err}",
                                            r.id
                                        )));
                                    }
                                }
                            }
                            emit(EngineEvent::CatalogChanged);
                        } else {
                            emit(EngineEvent::Error("Output folder is not configured".to_string()));
                        }
                    }
                    EngineCommand::EditTracksTags { track_ids, patch } => {
                        let db_clone = db.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                edit_tracks_tags(&db_clone, &track_ids, &patch)
                            })
                            .await;
                            match res {
                                Ok(results) => {
                                    let mut updated = 0usize;
                                    let mut failed = 0usize;
                                    for r in results {
                                        if r.success {
                                            updated += 1;
                                        } else {
                                            failed += 1;
                                            if let Some(err) = r.error {
                                                let _ = tx.send(EngineEvent::Error(format!(
                                                    "Edit tags failed (track #{}): {err}",
                                                    r.id
                                                )));
                                            }
                                        }
                                    }
                                    let _ = tx.send(EngineEvent::TagEditFinished {
                                        updated,
                                        failed,
                                        in_place: true,
                                    });
                                    let _ = tx.send(EngineEvent::CatalogChanged);
                                }
                                Err(join_err) => {
                                    error!("Edit tags task panicked: {join_err}");
                                    let _ = tx.send(EngineEvent::Error(format!(
                                        "Edit tags task error: {join_err}"
                                    )));
                                }
                            }
                            (rp)();
                        });
                    }
                    EngineCommand::TagTracksAsAi { track_ids } => {
                        let db_clone = db.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                tag_tracks_as_ai_in_place(&db_clone, &track_ids)
                            })
                            .await;
                            match res {
                                Ok(results) => {
                                    let mut updated = 0usize;
                                    let mut failed = 0usize;
                                    for r in results {
                                        if r.success {
                                            updated += 1;
                                        } else {
                                            failed += 1;
                                            if let Some(err) = r.error {
                                                let _ = tx.send(EngineEvent::Error(format!(
                                                    "AI comment tag failed (track #{}): {err}",
                                                    r.id
                                                )));
                                            }
                                        }
                                    }
                                    let _ = tx.send(EngineEvent::TagEditFinished {
                                        updated,
                                        failed,
                                        in_place: true,
                                    });
                                    let _ = tx.send(EngineEvent::CatalogChanged);
                                }
                                Err(join_err) => {
                                    error!("AI comment tag task panicked: {join_err}");
                                    let _ = tx.send(EngineEvent::Error(format!(
                                        "AI comment tag task error: {join_err}"
                                    )));
                                }
                            }
                            (rp)();
                        });
                    }
                    EngineCommand::SetReGenreDecision {
                        proposal_id,
                        decision,
                    } => {
                        if let Err(err) = db.set_regene_decision(proposal_id, &decision) {
                            emit(EngineEvent::Error(format!("Failed to update decision: {err}")));
                        } else {
                            emit(EngineEvent::CatalogChanged);
                        }
                    }
                    EngineCommand::BulkSetReGenreDecision {
                        min_confidence,
                        decision,
                    } => {
                        if let Err(err) = db.bulk_set_regene_decision(min_confidence, &decision) {
                            emit(EngineEvent::Error(format!(
                                "Failed to bulk update decisions: {err}"
                            )));
                        } else {
                            emit(EngineEvent::CatalogChanged);
                        }
                    }
                    EngineCommand::ApplyApprovedReGenre => {
                        let move_files = !config.is_in_place_mode();
                        if move_files && config.output_dir.is_none() {
                            emit(EngineEvent::Error(
                                "Output folder is not configured".to_string(),
                            ));
                        } else {
                            match apply_approved_regene_proposals_with_mode(
                                &db,
                                config.output_dir.as_deref(),
                                move_files,
                            ) {
                                Ok(results) => {
                                    let applied = results.iter().filter(|r| r.success).count();
                                    let failed = results.len() - applied;
                                    for r in results {
                                        if !r.success {
                                            if let Some(err) = r.error {
                                                emit(EngineEvent::Error(format!(
                                                    "Re-genre apply error: {err}"
                                                )));
                                            }
                                        }
                                    }
                                    emit(EngineEvent::ReGenreApplyFinished { applied, failed });
                                    emit(EngineEvent::CatalogChanged);
                                }
                                Err(err) => emit(EngineEvent::Error(format!(
                                    "Failed applying Re-genre changes: {err}"
                                ))),
                            }
                        }
                    }
                    EngineCommand::ExportPlaylist(options) => {
                        let db_clone = db.clone();
                        let tx = event_tx.clone();
                        let rp = repaint.clone();
                        tokio::spawn(async move {
                            let tx_prog = tx.clone();
                            let rp_prog = rp.clone();
                            let res = tokio::task::spawn_blocking(move || {
                                export_playlist(&db_clone, &options, |completed, total, item| {
                                    let _ = tx_prog.send(EngineEvent::TaskUpdated(TaskProgress {
                                        kind: TaskKind::ExportingPlaylist,
                                        completed,
                                        total,
                                        current_item: item.to_string(),
                                        detail: "Exporting playlist tracks...".to_string(),
                                    }));
                                    (rp_prog)();
                                })
                            })
                            .await;

                            let _ = tx.send(EngineEvent::TaskCleared(
                                TaskKind::ExportingPlaylist,
                            ));
                            match res {
                                Ok(Ok(summary)) => {
                                    let _ = tx.send(EngineEvent::CatalogChanged);
                                    let _ = tx.send(EngineEvent::PlaylistExportFinished(summary));
                                }
                                Ok(Err(err)) => {
                                    let _ = tx.send(EngineEvent::Error(format!(
                                        "Playlist export failed: {err}"
                                    )));
                                }
                                Err(join_err) => {
                                    error!("Playlist export task panicked: {join_err}");
                                    let _ = tx.send(EngineEvent::Error(format!(
                                        "Playlist export task error: {join_err}"
                                    )));
                                }
                            }
                            (rp)();
                        });
                    }
                    EngineCommand::ClearActivityLog => {
                        match db.clear_activity_log() {
                            Ok(_) => {
                                emit(EngineEvent::CatalogChanged);
                            }
                            Err(err) => {
                                emit(EngineEvent::Error(format!(
                                    "Failed clearing activity log: {err}"
                                )));
                            }
                        }
                    }
                    EngineCommand::TidyOutputFolders => {
                        if config.is_in_place_mode() {
                            emit(EngineEvent::Error(
                                "Tidy folders is disabled in DJ Tag-Only Mode".to_string(),
                            ));
                        } else if let Some(out_dir) = config.output_dir.clone() {
                            let db_clone = db.clone();
                            let tx = event_tx.clone();
                            let rp = repaint.clone();
                            tokio::spawn(async move {
                                let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                                    kind: TaskKind::TidyingFolders,
                                    completed: 0,
                                    total: 0,
                                    current_item: out_dir.display().to_string(),
                                    detail: "Moving legacy genre folders into MUSIC\\..."
                                        .to_string(),
                                }));
                                (rp)();

                                let res = tokio::task::spawn_blocking(move || {
                                    tidy_output_folders_into_music(&db_clone, &out_dir)
                                })
                                .await;

                                let _ = tx.send(EngineEvent::TaskCleared(
                                    TaskKind::TidyingFolders,
                                ));
                                match res {
                                    Ok(Ok(summary)) => {
                                        let _ = tx.send(EngineEvent::CatalogChanged);
                                        let _ = tx.send(EngineEvent::TidyFoldersFinished(summary));
                                    }
                                    Ok(Err(err)) => {
                                        let _ = tx.send(EngineEvent::Error(format!(
                                            "Tidy folders failed: {err}"
                                        )));
                                    }
                                    Err(join_err) => {
                                        error!("Tidy folders task panicked: {join_err}");
                                        let _ = tx.send(EngineEvent::Error(format!(
                                            "Tidy folders task error: {join_err}"
                                        )));
                                    }
                                }
                                (rp)();
                            });
                        } else {
                            emit(EngineEvent::Error(
                                "Output folder is not configured".to_string(),
                            ));
                        }
                    }
                }
            }

            Some(paths) = fs_rx.recv() => {
                if config.is_in_place_mode()
                    || !config.instant_watch_enabled
                    || config.disclaimer_accepted_version < CURRENT_DISCLAIMER_VERSION
                {
                    continue;
                }
                let mut added_any = false;
                for p in paths {
                    if is_ignored_watch_path(&p, config.output_dir.as_deref()) {
                        continue;
                    }
                    if is_relevant_or_partial(&p, config.pack_and_app_mode)
                        && !pending_watch_files.contains(&p)
                    {
                        if let Some(ref watch_dir) = config.watch_dir {
                            if let Ok(meta) = fs::metadata(&p) {
                                let size = meta.len();
                                let mtime_epoch = meta
                                    .modified()
                                    .ok()
                                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs() as i64)
                                    .unwrap_or(0);
                                if db
                                    .is_source_file_already_scanned(watch_dir, &p, size, mtime_epoch)
                                    .unwrap_or(false)
                                {
                                    continue;
                                }
                            }
                        }
                        pending_watch_files.push(p);
                        added_any = true;
                    }
                }
                if added_any {
                    let waiting_names: Vec<String> = pending_watch_files
                        .iter()
                        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(ToString::to_string))
                        .collect();
                    emit(EngineEvent::NewFilesDetected {
                        count: waiting_names.len(),
                        waiting_names,
                    });
                }
            }

            _ = tick_1s.tick() => {
                disk_tick_counter += 1;
                if disk_tick_counter.is_multiple_of(15) {
                    emit_disk_status(&config, &emit);
                }

                // Check if any watcher-detected files have now finished downloading
                if !pending_watch_files.is_empty() && config.watch_dir.is_some() && config.output_dir.is_some() {
                    let mut ready_count = 0usize;
                    let mut still_waiting_names = Vec::new();
                    let mut kept_paths = Vec::new();

                    for p in pending_watch_files.drain(..) {
                        match stability.check_path(&p, config.stability_delay_secs) {
                            FileStability::Ready => {
                                ready_count += 1;
                            }
                            FileStability::StillDownloading => {
                                if let Some(n) = p.file_name().and_then(|s| s.to_str()) {
                                    still_waiting_names.push(n.to_string());
                                }
                                kept_paths.push(p);
                            }
                            FileStability::NotFound => {
                                // Maybe a .crdownload finished and was renamed to .mp3/.zip; scan will pick it up
                                if !StabilityTracker::is_partial_extension(&p) {
                                    // Nothing left to track
                                } else {
                                    ready_count += 1;
                                }
                            }
                        }
                    }
                    pending_watch_files = kept_paths;

                    emit(EngineEvent::NewFilesDetected {
                        count: ready_count + still_waiting_names.len(),
                        waiting_names: still_waiting_names,
                    });

                    if ready_count > 0 {
                        if config.disclaimer_accepted_version >= CURRENT_DISCLAIMER_VERSION {
                            cancel_flag.store(false, Ordering::Relaxed);
                            run_pass_in_blocking(&config, &db, &mut stability, &cancel_flag, None, &event_tx, &repaint).await;
                            emit_disk_status(&config, &emit);
                        }
                        if config.scan_interval_secs > 0 {
                            seconds_until_scan = config.scan_interval_secs.max(10);
                        }
                    }
                }

                if catchup_pending && !rescan_in_progress.load(Ordering::Relaxed) {
                    catchup_pending = false;
                    if should_run_catchup_scan(&config) {
                        cancel_flag.store(false, Ordering::Relaxed);
                        run_pass_in_blocking(&config, &db, &mut stability, &cancel_flag, None, &event_tx, &repaint).await;
                        emit_disk_status(&config, &emit);
                        if config.scan_interval_secs > 0 {
                            seconds_until_scan = config.scan_interval_secs.max(10);
                        }
                    }
                }

                if should_run_safety_sweep(&config) {
                    seconds_until_scan = seconds_until_scan.saturating_sub(1);
                    emit(EngineEvent::CountdownTick {
                        seconds_remaining: seconds_until_scan,
                        auto_scan_enabled: true,
                    });
                    if seconds_until_scan == 0 {
                        cancel_flag.store(false, Ordering::Relaxed);
                        run_pass_in_blocking(&config, &db, &mut stability, &cancel_flag, None, &event_tx, &repaint).await;
                        emit_disk_status(&config, &emit);
                        seconds_until_scan = config.scan_interval_secs.max(10);
                    }
                } else {
                    emit(EngineEvent::CountdownTick {
                        seconds_remaining: seconds_until_scan,
                        auto_scan_enabled: false,
                    });
                }
            }
        }
    }

    drop(active_watcher);
}

fn should_run_catchup_scan(config: &AppConfig) -> bool {
    !config.is_in_place_mode()
        && config.disclaimer_accepted_version >= CURRENT_DISCLAIMER_VERSION
        && config.instant_watch_enabled
        && config.auto_watch_catchup_scan
        && config.watch_dir.is_some()
        && config.output_dir.is_some()
}

fn should_run_safety_sweep(config: &AppConfig) -> bool {
    !config.is_in_place_mode()
        && config.disclaimer_accepted_version >= CURRENT_DISCLAIMER_VERSION
        && config.instant_watch_enabled
        && config.scan_interval_secs > 0
        && config.watch_dir.is_some()
        && config.output_dir.is_some()
}

async fn run_pass_in_blocking(
    config: &AppConfig,
    db: &CatalogDb,
    stability: &mut StabilityTracker,
    cancel_flag: &Arc<AtomicBool>,
    dry_run_override: Option<bool>,
    event_tx: &UnboundedSender<EngineEvent>,
    repaint: &Arc<dyn Fn() + Send + Sync>,
) -> Option<crate::events::PassSummary> {
    let cfg = config.clone();
    let db_clone = db.clone();
    let cancel = cancel_flag.clone();
    let tx = event_tx.clone();
    let rp = repaint.clone();

    // Move stability tracker cleanly across blocking task boundary
    let mut stab = std::mem::take(stability);
    let res = tokio::task::spawn_blocking(move || {
        let out = run_processing_pass(&cfg, &db_clone, &mut stab, &cancel, dry_run_override, |evt| {
            let _ = tx.send(evt);
            (rp)();
        });
        (stab, out)
    })
    .await;

    match res {
        Ok((returned_stab, Ok(summary))) => {
            *stability = returned_stab;
            Some(summary)
        }
        Ok((returned_stab, Err(err))) => {
            *stability = returned_stab;
            error!("Processing pass failed: {err}");
            let _ = event_tx.send(EngineEvent::Error(format!("{err}")));
            (repaint)();
            None
        }
        Err(join_err) => {
            error!("Engine task panicked: {join_err}");
            let _ = event_tx.send(EngineEvent::Error(format!("Engine task error: {join_err}")));
            (repaint)();
            None
        }
    }
}

fn spawn_db_rescan(
    config: &AppConfig,
    db: &CatalogDb,
    event_tx: &UnboundedSender<EngineEvent>,
    repaint: &Arc<dyn Fn() + Send + Sync>,
    in_progress: &Arc<AtomicBool>,
    manual: bool,
) {
    if in_progress.swap(true, Ordering::SeqCst) {
        return;
    }

        let cfg = config.clone();
        let db_clone = db.clone();
        let tx = event_tx.clone();
        let rp = repaint.clone();
        let guard = in_progress.clone();

        tokio::spawn(async move {
            let _ = tx.send(EngineEvent::TaskUpdated(TaskProgress {
                kind: TaskKind::RescanningDb,
                completed: 0,
                total: 0,
                current_item: String::new(),
                detail: "Verifying library files on disk…".to_string(),
            }));
            (rp)();

            let tx_prog = tx.clone();
            let rp_prog = rp.clone();
            let res = tokio::task::spawn_blocking(move || {
                let genre_engine = GenreEngine::new(&cfg.genre_aliases);
                rescan_library_database_with_mode(
                    &db_clone,
                    cfg.output_dir.as_deref(),
                    cfg.library_mode,
                    &genre_engine,
                    manual,
                    |completed, total, item| {
                        let _ = tx_prog.send(EngineEvent::TaskUpdated(TaskProgress {
                            kind: TaskKind::RescanningDb,
                            completed,
                            total,
                            current_item: item.to_string(),
                            detail: if total > 0 {
                                format!("Indexing tags ({completed}/{total})...")
                            } else {
                                "Verifying library files on disk...".to_string()
                            },
                        }));
                        (rp_prog)();
                    },
                )
            })
            .await;

        guard.store(false, Ordering::SeqCst);
        let _ = tx.send(EngineEvent::TaskCleared(TaskKind::RescanningDb));

        match res {
            Ok(Ok(summary)) => {
                let _ = tx.send(EngineEvent::CatalogChanged);
                let _ = tx.send(EngineEvent::DatabaseRescanFinished(summary));
            }
            Ok(Err(err)) => {
                if manual {
                    let _ = tx.send(EngineEvent::Error(format!("Database rescan failed: {err}")));
                } else {
                    warn!("Startup database rescan skipped: {err}");
                }
            }
            Err(join_err) => {
                error!("Database rescan task panicked: {join_err}");
                if manual {
                    let _ = tx.send(EngineEvent::Error(format!(
                        "Database rescan task error: {join_err}"
                    )));
                }
            }
        }
        (rp)();
    });
}

fn setup_watcher(
    config: &AppConfig,
    fs_tx: UnboundedSender<Vec<PathBuf>>,
) -> Option<ActiveWatcher> {
    if config.is_in_place_mode()
        || !config.instant_watch_enabled
        || config.disclaimer_accepted_version < CURRENT_DISCLAIMER_VERSION
    {
        return None;
    }
    let watch_dir = config.watch_dir.as_ref()?;
    if !watch_dir.exists() {
        return None;
    }

    let tx = fs_tx;
    let mut debouncer = match new_debouncer(
        Duration::from_millis(600),
        move |res: DebounceEventResult| {
            if let Ok(events) = res {
                let paths: Vec<PathBuf> = events.into_iter().map(|e| e.path).collect();
                if !paths.is_empty() {
                    let _ = tx.send(paths);
                }
            }
        },
    ) {
        Ok(d) => d,
        Err(err) => {
            warn!("Could not initialize filesystem watcher: {err}");
            return None;
        }
    };

    if let Err(err) = debouncer
        .watcher()
        .watch(watch_dir, RecursiveMode::Recursive)
    {
        warn!("Could not watch {}: {err}", watch_dir.display());
        return None;
    }

    info!("Watching {} for new downloads", watch_dir.display());
    Some(ActiveWatcher {
        _debouncer: debouncer,
    })
}

fn emit_disk_status<F>(config: &AppConfig, emit: &F)
where
    F: Fn(EngineEvent),
{
    let watch_disk = if config.is_in_place_mode() {
        None
    } else {
        config
            .watch_dir
            .as_deref()
            .and_then(|p| check_disk_status(p, config.low_disk_warn_gb, config.low_disk_critical_gb))
    };
    let output_disk = config
        .output_dir
        .as_deref()
        .and_then(|p| check_disk_status(p, config.low_disk_warn_gb, config.low_disk_critical_gb));

    emit(EngineEvent::DiskStatusUpdated {
        watch_disk,
        output_disk,
    });
}

fn is_ignored_watch_path(path: &Path, output_dir: Option<&Path>) -> bool {
    if path
        .components()
        .any(|c| c.as_os_str() == ".muzjetter_tmp")
    {
        return true;
    }
    if let Some(out) = output_dir {
        if path.starts_with(out) {
            return true;
        }
    }
    false
}

fn is_relevant_or_partial(path: &Path, pack_and_app_mode: bool) -> bool {
    if !pack_and_app_mode && AudioFormat::from_path(path).is_some() {
        return true;
    }
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        return true;
    }
    StabilityTracker::is_partial_extension(path)
}
