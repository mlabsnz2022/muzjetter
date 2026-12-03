use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use notify_debouncer_mini::notify::RecursiveMode;
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tracing::{error, info, warn};

use crate::config::AppConfig;
use crate::db::CatalogDb;
use crate::disk::check_disk_status;
use crate::events::{EngineCommand, EngineEvent};
use crate::organizer::{
    delete_pending_zips, delete_tracks, keep_pending_zips, reassign_track_genre,
    run_processing_pass, undo_last_batch,
};
use crate::scanner::AudioFormat;
use crate::stability::{FileStability, StabilityTracker};

/// Handle used by the GUI to send commands and receive live events from the background engine.
pub struct EngineHandle {
    cmd_tx: UnboundedSender<EngineCommand>,
    event_rx: UnboundedReceiver<EngineEvent>,
}

impl EngineHandle {
    pub fn spawn<R>(initial_config: AppConfig, db: CatalogDb, on_repaint: R) -> Self
    where
        R: Fn() + Send + Sync + 'static,
    {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let repaint = Arc::new(on_repaint);

        std::thread::Builder::new()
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
                ));
            })
            .expect("Failed to spawn engine thread");

        Self { cmd_tx, event_rx }
    }

    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn try_recv_event(&mut self) -> Option<EngineEvent> {
        self.event_rx.try_recv().ok()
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
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let mut seconds_until_scan = config.scan_interval_secs.max(10);

    let mut tick_1s = tokio::time::interval(Duration::from_secs(1));
    tick_1s.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut disk_tick_counter = 0u64;

    loop {
        tokio::select! {
            Some(cmd) = cmd_rx.recv() => {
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
                            || new_cfg.instant_watch_enabled != config.instant_watch_enabled;
                        let interval_changed = new_cfg.scan_interval_secs != config.scan_interval_secs;
                        config = new_cfg;
                        if let Err(err) = config.save() {
                            emit(EngineEvent::Error(format!("Failed to save config: {err}")));
                        }
                        if watch_changed {
                            pending_watch_files.clear();
                            active_watcher = setup_watcher(&config, fs_tx.clone());
                        }
                        if interval_changed {
                            seconds_until_scan = config.scan_interval_secs.max(10);
                        }
                        emit_disk_status(&config, &emit);
                        emit(EngineEvent::CountdownTick {
                            seconds_remaining: seconds_until_scan,
                            auto_scan_enabled: config.auto_scan_enabled,
                        });
                    }
                    EngineCommand::ScanNow { dry_run_override } => {
                        cancel_flag.store(false, Ordering::Relaxed);
                        run_pass_in_blocking(&config, &db, &mut stability, &cancel_flag, dry_run_override, &event_tx, &repaint).await;
                        emit_disk_status(&config, &emit);
                        seconds_until_scan = config.scan_interval_secs.max(10);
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
                        if let Some(ref out_dir) = config.output_dir {
                            match reassign_track_genre(&db, out_dir, track_id, &new_genre) {
                                Ok(_) => emit(EngineEvent::CatalogChanged),
                                Err(err) => emit(EngineEvent::Error(format!("Reassign genre failed: {err}"))),
                            }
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
                }
            }

            Some(paths) = fs_rx.recv() => {
                if !config.instant_watch_enabled {
                    continue;
                }
                let mut added_any = false;
                for p in paths {
                    if is_ignored_watch_path(&p, config.output_dir.as_deref()) {
                        continue;
                    }
                    if is_relevant_or_partial(&p) && !pending_watch_files.contains(&p) {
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
                        cancel_flag.store(false, Ordering::Relaxed);
                        run_pass_in_blocking(&config, &db, &mut stability, &cancel_flag, None, &event_tx, &repaint).await;
                        emit_disk_status(&config, &emit);
                        seconds_until_scan = config.scan_interval_secs.max(10);
                    }
                }

                if config.auto_scan_enabled && config.watch_dir.is_some() && config.output_dir.is_some() {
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

async fn run_pass_in_blocking(
    config: &AppConfig,
    db: &CatalogDb,
    stability: &mut StabilityTracker,
    cancel_flag: &Arc<AtomicBool>,
    dry_run_override: Option<bool>,
    event_tx: &UnboundedSender<EngineEvent>,
    repaint: &Arc<dyn Fn() + Send + Sync>,
) {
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
        Ok((returned_stab, Ok(_summary))) => {
            *stability = returned_stab;
        }
        Ok((returned_stab, Err(err))) => {
            *stability = returned_stab;
            error!("Processing pass failed: {err}");
            let _ = event_tx.send(EngineEvent::Error(format!("{err}")));
            (repaint)();
        }
        Err(join_err) => {
            error!("Engine task panicked: {join_err}");
            let _ = event_tx.send(EngineEvent::Error(format!("Engine task error: {join_err}")));
            (repaint)();
        }
    }
}

fn setup_watcher(
    config: &AppConfig,
    fs_tx: UnboundedSender<Vec<PathBuf>>,
) -> Option<ActiveWatcher> {
    if !config.instant_watch_enabled {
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
    let watch_disk = config
        .watch_dir
        .as_deref()
        .and_then(|p| check_disk_status(p, config.low_disk_warn_gb, config.low_disk_critical_gb));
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

fn is_relevant_or_partial(path: &Path) -> bool {
    if AudioFormat::from_path(path).is_some() {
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
