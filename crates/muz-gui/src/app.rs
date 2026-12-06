use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Color32, ProgressBar, RichText, Ui};
use muz_core::{
    count_files_in_dir, count_legacy_root_genre_folders, inspect_watch_folder_safety,
    is_ai_detector_model_installed, is_model_installed, is_watch_dir_acknowledged,
    normalize_db_path, ActivityRecord, AiDetectionCounts, AiDetectionRow, AiVerdict,
    AmbiguousZipRecord, AppConfig, CatalogDb, DashboardStats, DiskHealth, DiskStatus,
    EngineCommand, EngineEvent, EngineHandle, GenreCount, OutputSwitchBehavior, PendingZipRecord,
    PlaylistSummary, ReGenreCounts, ReGenreProposalRow, ReGenreScope, RiskLevel, TaskKind,
    TaskProgress, TrackRecord, WatchFolderSafetyReport, CURRENT_DISCLAIMER_VERSION,
};

use crate::audio::AudioPlayer;
use crate::theme::{
    apply_studio_theme, card_frame, status_pill, styled_tab_button, ACCENT_AMBER, ACCENT_CYAN,
    ACCENT_EMERALD, ACCENT_LIME, ACCENT_ORANGE, ACCENT_PINK, ACCENT_PURPLE, ACCENT_RED,
    BG_ELEVATED, BG_SURFACE, BORDER_SUBTLE, TEXT_MUTED, TEXT_ON_ACCENT, TEXT_PRIMARY,
};
use crate::views::ai_detect_tab::{render_ai_detect_tab, AiDetectViewState};
use crate::views::dashboard::{open_in_explorer, render_dashboard, DashboardAction};
use crate::views::library::{render_library, LibraryViewState};
use crate::views::playlist::{render_playlist_panel, PlaylistViewState};
use crate::views::regene_tab::{render_regene_tab, ReGenreViewState};
use crate::views::settings::{render_settings, SettingsViewState};
use crate::views::tasks::{render_active_tasks_drawer, task_kind_key};
use crate::views::zip_cleanup::{render_zip_cleanup, ZipCleanupState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Dashboard,
    ZipCleanup,
    Library,
    Settings,
    ReGenre,
    AiDetector,
}

pub struct MuzJetterApp {
    config: AppConfig,
    db: CatalogDb,
    engine: EngineHandle,
    active_tab: ActiveTab,

    // Live engine telemetry
    is_scanning: bool,
    tasks: BTreeMap<u8, TaskProgress>,
    watch_disk: Option<DiskStatus>,
    output_disk: Option<DiskStatus>,
    low_disk_pause_msg: Option<String>,
    new_files_count: usize,
    waiting_download_names: Vec<String>,
    new_files_seen_at: Option<Instant>,
    last_error: Option<String>,
    last_summary_text: Option<String>,

    // Cached DB snapshots refreshed on CatalogChanged / view filter changes
    stats: DashboardStats,
    genres: Vec<GenreCount>,
    pending_zips: Vec<PendingZipRecord>,
    ambiguous_zips: Vec<AmbiguousZipRecord>,
    activity: Vec<ActivityRecord>,
    tracks: Vec<TrackRecord>,
    scanned_history_count: usize,
    regene_model_installed: bool,
    regene_counts: ReGenreCounts,
    regene_proposals: Vec<ReGenreProposalRow>,
    ai_model_installed: bool,
    ai_counts: AiDetectionCounts,
    ai_rows: Vec<AiDetectionRow>,
    ai_badges: HashMap<i64, (AiVerdict, f32)>,
    playlists: Vec<PlaylistSummary>,
    playlist_draft_tracks: Vec<TrackRecord>,
    legacy_root_genre_count: usize,
    errored_zip_count: usize,

    // View states
    activity_filter: String,
    zip_state: ZipCleanupState,
    library_state: LibraryViewState,
    playlist_state: PlaylistViewState,
    settings_state: SettingsViewState,
    regene_state: ReGenreViewState,
    ai_state: AiDetectViewState,
    audio: AudioPlayer,
    theme_applied: bool,

    // First-run disclaimer & DJ library safety guard
    disclaimer_checked: bool,
    disclaimer_start_copy_mode: bool,
    force_show_disclaimer: bool,
    pending_watch_safety: Option<PendingWatchSafety>,
    pending_output_switch: Option<PendingOutputSwitch>,
}

struct PendingWatchSafety {
    report: WatchFolderSafetyReport,
    target_watch_dir: PathBuf,
    start_scan_after: bool,
    enable_auto_watch_after: bool,
    confirmed_risk: bool,
}

struct PendingOutputSwitch {
    target_output_dir: PathBuf,
    /// `(profile_id, profile_name, saved_track_count)` if `target_output_dir` already has a saved library profile.
    existing_profile: Option<(String, String, Option<usize>)>,
    rescan_on_create: bool,
}

impl MuzJetterApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: AppConfig, db: CatalogDb) -> Self {
        let ctx = cc.egui_ctx.clone();
        let engine = EngineHandle::spawn(config.clone(), db.clone(), move || {
            ctx.request_repaint();
        });
        let audio = AudioPlayer::new(config.audio_output_device.clone(), config.audio_volume);
        let disclaimer_start_copy_mode = config.copy_instead_of_move;

        let mut app = Self {
            config,
            db,
            engine,
            active_tab: ActiveTab::Dashboard,
            is_scanning: false,
            tasks: BTreeMap::new(),
            watch_disk: None,
            output_disk: None,
            low_disk_pause_msg: None,
            new_files_count: 0,
            waiting_download_names: Vec::new(),
            new_files_seen_at: None,
            last_error: None,
            last_summary_text: None,
            stats: DashboardStats::default(),
            genres: Vec::new(),
            pending_zips: Vec::new(),
            ambiguous_zips: Vec::new(),
            activity: Vec::new(),
            tracks: Vec::new(),
            scanned_history_count: 0,
            regene_model_installed: is_model_installed(),
            regene_counts: ReGenreCounts::default(),
            regene_proposals: Vec::new(),
            ai_model_installed: is_ai_detector_model_installed(),
            ai_counts: AiDetectionCounts::default(),
            ai_rows: Vec::new(),
            ai_badges: HashMap::new(),
            playlists: Vec::new(),
            playlist_draft_tracks: Vec::new(),
            legacy_root_genre_count: 0,
            errored_zip_count: 0,
            activity_filter: String::new(),
            zip_state: ZipCleanupState::default(),
            library_state: LibraryViewState::default(),
            playlist_state: PlaylistViewState::default(),
            settings_state: SettingsViewState::default(),
            regene_state: ReGenreViewState::default(),
            ai_state: AiDetectViewState::default(),
            audio,
            theme_applied: false,
            disclaimer_checked: false,
            disclaimer_start_copy_mode,
            force_show_disclaimer: false,
            pending_watch_safety: None,
            pending_output_switch: None,
        };
        app.refresh_catalog_views();
        app
    }

    fn refresh_catalog_views(&mut self) {
        let hide_loops = self.config.hide_loops_in_library;
        self.stats = self.db.dashboard_stats_filtered(hide_loops).unwrap_or_default();
        self.genres = self.db.genre_counts_filtered(hide_loops).unwrap_or_default();
        self.pending_zips = self.db.list_pending_zips().unwrap_or_default();
        self.ambiguous_zips = self.db.list_ambiguous_zips().unwrap_or_default();
        self.activity = self.db.list_activity(150).unwrap_or_default();
        self.legacy_root_genre_count = self
            .config
            .output_dir
            .as_deref()
            .map(count_legacy_root_genre_folders)
            .unwrap_or(0);
        self.errored_zip_count = self
            .config
            .output_dir
            .as_deref()
            .map(|d| count_files_in_dir(&d.join("ERRORED")))
            .unwrap_or(0);
        self.refresh_scanned_history_count();
        self.refresh_tracks_only();
        self.refresh_playlists_only();
        self.refresh_regene_only();
        self.refresh_ai_only();
    }

    fn refresh_playlists_only(&mut self) {
        self.playlists = self.db.list_playlists().unwrap_or_default();
        self.playlist_draft_tracks = self
            .db
            .get_tracks_by_ids(&self.playlist_state.draft_track_ids)
            .unwrap_or_default();
        if self.playlist_draft_tracks.len() != self.playlist_state.draft_track_ids.len() {
            self.playlist_state.draft_track_ids =
                self.playlist_draft_tracks.iter().map(|t| t.id).collect();
        }
    }

    fn refresh_regene_only(&mut self) {
        self.regene_counts = self.db.regene_counts().unwrap_or_default();
        self.regene_proposals = self
            .db
            .list_regene_proposals(Some(self.regene_state.filter.as_db_filter()))
            .unwrap_or_default();
    }

    fn refresh_ai_only(&mut self) {
        self.ai_counts = self.db.ai_detection_counts().unwrap_or_default();
        self.ai_rows = self
            .db
            .list_ai_detections(self.ai_state.filter.as_db_filter(), &self.ai_state.search)
            .unwrap_or_default();
        self.ai_badges = self.db.ai_verdict_map().unwrap_or_default();
    }

    fn refresh_scanned_history_count(&mut self) {
        self.scanned_history_count = self
            .config
            .watch_dir
            .as_deref()
            .and_then(|w| self.db.count_scanned_for_root(w).ok())
            .unwrap_or(0);
    }

    fn refresh_tracks_only(&mut self) {
        let hide_loops = self.config.hide_loops_in_library;
        if hide_loops {
            self.library_state
                .genre_filters
                .retain(|g| !g.eq_ignore_ascii_case("loops"));
        }
        let filters: Vec<String> = self.library_state.genre_filters.iter().cloned().collect();
        self.tracks = self
            .db
            .list_tracks_filtered_multi(
                self.library_state.filter,
                &self.library_state.search,
                &filters,
                self.library_state.exclude_genre_filters,
                hide_loops,
                10_000,
            )
            .unwrap_or_default();
    }

    fn pump_engine_events(&mut self) {
        let mut need_refresh = false;
        while let Some(evt) = self.engine.try_recv_event() {
            match evt {
                EngineEvent::EngineStarted => {}
                EngineEvent::ScanStarted { dry_run } => {
                    self.is_scanning = true;
                    self.last_error = None;
                    self.low_disk_pause_msg = None;
                    self.last_summary_text = if dry_run {
                        Some("Dry Run scan in progress…".to_string())
                    } else {
                        Some("Scanning & organizing…".to_string())
                    };
                }
                EngineEvent::TaskUpdated(tp) => {
                    self.tasks.insert(task_kind_key(tp.kind), tp);
                }
                EngineEvent::TaskCleared(kind) => {
                    self.tasks.remove(&task_kind_key(kind));
                }
                EngineEvent::NewFilesDetected {
                    count,
                    waiting_names,
                } => {
                    self.new_files_count = count;
                    self.waiting_download_names = waiting_names;
                    if count > 0 || !self.waiting_download_names.is_empty() {
                        self.new_files_seen_at = Some(Instant::now());
                    }
                }
                EngineEvent::CountdownTick {
                    seconds_remaining: _,
                    auto_scan_enabled: _,
                } => {}
                EngineEvent::DiskStatusUpdated {
                    watch_disk,
                    output_disk,
                } => {
                    self.watch_disk = watch_disk;
                    self.output_disk = output_disk;
                }
                EngineEvent::LowDiskPause {
                    drive,
                    available_gb,
                    critical_gb,
                } => {
                    self.low_disk_pause_msg = Some(format!(
                        "LOW DISK SPACE on {drive}: {available_gb:.2} GB free (critical threshold {critical_gb:.2} GB) - processing paused!"
                    ));
                }
                EngineEvent::ZipReadyForCleanup { .. } => {
                    need_refresh = true;
                }
                EngineEvent::ScanFinished(summary) => {
                    self.is_scanning = false;
                    self.tasks.clear();
                    let prefix = if summary.dry_run { "[Dry Run] " } else { "" };
                    let any_new = summary.sorted_count
                        + summary.unknown_count
                        + summary.dupe_count
                        + summary.zips_extracted;
                    let text = if any_new == 0 && summary.skipped_already_scanned > 0 {
                        format!(
                            "{prefix}Up to date • {} already-scanned file(s) skipped",
                            summary.skipped_already_scanned
                        )
                    } else {
                        let mut parts = vec![
                            format!("Sorted: {}", summary.sorted_count),
                            format!("Unknown: {}", summary.unknown_count),
                            format!("Dupes: {}", summary.dupe_count),
                            format!("ZIPs: {}", summary.zips_extracted),
                        ];
                        if summary.sample_packs_extracted > 0 {
                            parts.push(format!("Sample Packs: {}", summary.sample_packs_extracted));
                        }
                        if summary.apps_extracted > 0 {
                            parts.push(format!("Apps: {}", summary.apps_extracted));
                        }
                        if summary.ambiguous_zips_queued > 0 {
                            parts.push(format!("Needs Review: {}", summary.ambiguous_zips_queued));
                        }
                        if summary.errored_zips_moved > 0 {
                            parts.push(format!("Errored ZIPs: {}", summary.errored_zips_moved));
                        }
                        if summary.skipped_already_scanned > 0 {
                            parts.push(format!("Skipped: {}", summary.skipped_already_scanned));
                        }
                        format!("{prefix}{}", parts.join(" • "))
                    };
                    self.last_summary_text = Some(text);
                    if let Some(first_err) = summary.errors.first() {
                        self.last_error = Some(first_err.clone());
                    }
                    need_refresh = true;
                }
                EngineEvent::CatalogChanged => {
                    need_refresh = true;
                }
                EngineEvent::DatabaseRescanFinished(summary) => {
                    let mut parts = Vec::new();
                    if summary.removed_tracks > 0 {
                        parts.push(format!("removed {} missing track(s)", summary.removed_tracks));
                    }
                    if summary.removed_pending_zips > 0 {
                        parts.push(format!(
                            "removed {} missing ZIP(s)",
                            summary.removed_pending_zips
                        ));
                    }
                    if summary.added_tracks > 0 {
                        parts.push(format!("added {} track(s)", summary.added_tracks));
                    }
                    self.last_summary_text = Some(if parts.is_empty() {
                        format!(
                            "DB Rescan: verified {} track(s) on disk",
                            summary.checked_tracks
                        )
                    } else {
                        format!("DB Rescan: {}", parts.join(" • "))
                    });
                    if let Some(playing_path) = self.audio.current_path() {
                        if !playing_path.is_file() {
                            self.audio.stop();
                        }
                    }
                    need_refresh = true;
                }
                EngineEvent::ReGenreModelStatusChanged { installed } => {
                    self.regene_model_installed = installed;
                    need_refresh = true;
                }
                EngineEvent::ReGenreAnalysisFinished(summary) => {
                    self.last_summary_text = Some(format!(
                        "Re-genre: {} analyzed • {} matched • {} flagged",
                        summary.analyzed_count, summary.matched_count, summary.flagged_count
                    ));
                    need_refresh = true;
                }
                EngineEvent::ReGenreApplyFinished { applied, failed } => {
                    self.last_summary_text = Some(format!(
                        "Re-genre applied: {applied} updated{}",
                        if failed > 0 {
                            format!(" • {failed} failed")
                        } else {
                            String::new()
                        }
                    ));
                    need_refresh = true;
                }
                EngineEvent::AiDetectorModelStatusChanged { installed } => {
                    self.ai_model_installed = installed;
                    need_refresh = true;
                }
                EngineEvent::AiDetectionFinished(summary) => {
                    self.last_summary_text = Some(format!(
                        "AI Detector: {} scanned • {} Likely AI • {} Uncertain • {} Human",
                        summary.analyzed_count,
                        summary.likely_ai_count,
                        summary.uncertain_count,
                        summary.likely_human_count
                    ));
                    need_refresh = true;
                }
                EngineEvent::PlaylistExportFinished(summary) => {
                    let msg = format!(
                        "Set \"{}\" exported: {} track(s) -> {}",
                        summary.playlist_name,
                        summary.exported_count,
                        summary.export_dir.display()
                    );
                    self.last_summary_text = Some(msg.clone());
                    self.playlist_state.last_exported_dir = Some(summary.export_dir);
                    self.playlist_state.status_banner = Some(msg);
                    if let Some(first_err) = summary.errors.first() {
                        self.last_error = Some(first_err.clone());
                    }
                    need_refresh = true;
                }
                EngineEvent::TidyFoldersFinished(summary) => {
                    self.last_summary_text = Some(format!(
                        "Tidied {} genre folder(s) ({} file(s), {} DB record(s) updated) into MUSIC\\",
                        summary.folders_moved, summary.files_moved, summary.db_rows_updated
                    ));
                    if let Some(first_err) = summary.errors.first() {
                        self.last_error = Some(first_err.clone());
                    }
                    need_refresh = true;
                }
                EngineEvent::Error(err) => {
                    self.last_error = Some(err);
                    need_refresh = true;
                }
            }
        }

        if need_refresh {
            self.refresh_catalog_views();
        }
    }

    fn render_top_controls(&mut self, ui: &mut Ui) {
        let mut config_changed = false;

        card_frame().show(ui, |ui| {
            // Row 1: App title + primary controls
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("MuzJetter")
                        .size(18.0)
                        .strong()
                        .color(ACCENT_CYAN),
                );

                ui.separator();

                let disclaimer_ok =
                    self.config.disclaimer_accepted_version >= CURRENT_DISCLAIMER_VERSION;
                let can_scan = disclaimer_ok
                    && self.config.watch_dir.is_some()
                    && self.config.output_dir.is_some()
                    && !self.is_scanning;

                ui.add_enabled_ui(can_scan, |ui| {
                    if ui
                        .button(RichText::new("▶ Scan Now").strong().color(ACCENT_EMERALD))
                        .clicked()
                    {
                        let mut blocked_for_safety = false;
                        if !self.config.dry_run
                            && !self.config.copy_instead_of_move
                            && !self.config.pack_and_app_mode
                        {
                            if let Some(ref wdir) = self.config.watch_dir {
                                if !is_watch_dir_acknowledged(&self.config, wdir) {
                                    let report = inspect_watch_folder_safety(
                                        wdir,
                                        self.config.output_dir.as_deref(),
                                    );
                                    if report.is_risky() {
                                        self.pending_watch_safety = Some(PendingWatchSafety {
                                            report,
                                            target_watch_dir: wdir.clone(),
                                            start_scan_after: true,
                                            enable_auto_watch_after: false,
                                            confirmed_risk: false,
                                        });
                                        blocked_for_safety = true;
                                    }
                                }
                            }
                        }
                        if !blocked_for_safety {
                            self.engine.send(EngineCommand::ScanNow {
                                dry_run_override: None,
                            });
                        }
                    }
                });

                egui::Frame::none()
                    .fill(BG_ELEVATED)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(2.0))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let is_music = !self.config.pack_and_app_mode;
                        let music_btn = egui::Button::new(if is_music {
                            RichText::new("🎵 Music").strong().color(TEXT_ON_ACCENT)
                        } else {
                            RichText::new("🎵 Music").color(TEXT_MUTED)
                        })
                        .fill(if is_music {
                            ACCENT_CYAN
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(egui::Stroke::NONE)
                        .rounding(egui::Rounding::same(6.0));
                        if ui
                            .add(music_btn)
                            .on_hover_text(
                                "Music mode: sorts loose MP3/WAV tracks and music ZIPs by genre, plus auto-routes sample packs and apps.",
                            )
                            .clicked()
                            && self.config.pack_and_app_mode
                        {
                            self.config.pack_and_app_mode = false;
                            config_changed = true;
                        }

                        let is_packs = self.config.pack_and_app_mode;
                        let packs_btn = egui::Button::new(if is_packs {
                            RichText::new("📦 Packs & Apps").strong().color(TEXT_ON_ACCENT)
                        } else {
                            RichText::new("📦 Packs & Apps").color(TEXT_MUTED)
                        })
                        .fill(if is_packs {
                            ACCENT_PURPLE
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(egui::Stroke::NONE)
                        .rounding(egui::Rounding::same(6.0));
                        if ui
                            .add(packs_btn)
                            .on_hover_text(
                                "Packs & Apps mode: ignores all loose MP3/WAV files. Extracts app/VST ZIPs to APPS\\ and all other non-empty ZIPs to SAMPLEPACKS\\ (nothing enters music genre folders).",
                            )
                            .clicked()
                            && !self.config.pack_and_app_mode
                        {
                            self.config.pack_and_app_mode = true;
                            config_changed = true;
                        }
                    });

                if self.config.pack_and_app_mode {
                    status_pill(ui, "MP3/WAV ignored", ACCENT_PURPLE);
                }

                if ui
                    .checkbox(&mut self.config.dry_run, "Dry Run")
                    .on_hover_text("Preview what would happen without moving or extracting any files")
                    .changed()
                {
                    config_changed = true;
                }

                if self.config.copy_instead_of_move {
                    status_pill(ui, "COPY MODE", ACCENT_EMERALD);
                }

                ui.separator();

                ui.add_enabled_ui(disclaimer_ok, |ui| {
                    let is_watching = self.config.instant_watch_enabled;
                    let watch_btn = egui::Button::new(if is_watching {
                        RichText::new("👁 Auto-Watch: ON")
                            .strong()
                            .color(TEXT_ON_ACCENT)
                    } else {
                        RichText::new("👁 Auto-Watch: OFF").color(TEXT_MUTED)
                    })
                    .fill(if is_watching {
                        ACCENT_EMERALD
                    } else {
                        BG_ELEVATED
                    })
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if is_watching {
                            ACCENT_EMERALD
                        } else {
                            BORDER_SUBTLE
                        },
                    ))
                    .rounding(egui::Rounding::same(6.0));
                    if ui
                        .add(watch_btn)
                        .on_hover_text(
                            "Instant filesystem watcher: processes new downloads automatically as soon as they finish. Catch-up & fallback sweep options live in Settings.",
                        )
                        .clicked()
                    {
                        if is_watching {
                            self.config.instant_watch_enabled = false;
                            config_changed = true;
                        } else {
                            let mut blocked_for_safety = false;
                            if !self.config.dry_run
                                && !self.config.copy_instead_of_move
                                && !self.config.pack_and_app_mode
                            {
                                if let Some(ref wdir) = self.config.watch_dir {
                                    if !is_watch_dir_acknowledged(&self.config, wdir) {
                                        let report = inspect_watch_folder_safety(
                                            wdir,
                                            self.config.output_dir.as_deref(),
                                        );
                                        if report.is_risky() {
                                            self.pending_watch_safety = Some(PendingWatchSafety {
                                                report,
                                                target_watch_dir: wdir.clone(),
                                                start_scan_after: false,
                                                enable_auto_watch_after: true,
                                                confirmed_risk: false,
                                            });
                                            blocked_for_safety = true;
                                        }
                                    }
                                }
                            }
                            if !blocked_for_safety {
                                self.config.instant_watch_enabled = true;
                                config_changed = true;
                            }
                        }
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let is_settings = self.active_tab == ActiveTab::Settings;
                    if styled_tab_button(ui, is_settings, "⚙ Settings", TEXT_PRIMARY)
                        .on_hover_text("Open Settings (Watch behavior, audio output, genres, libraries)")
                        .clicked()
                    {
                        self.active_tab = ActiveTab::Settings;
                    }
                    if let Some(ref txt) = self.last_summary_text {
                        ui.label(RichText::new(txt).size(12.0).color(TEXT_MUTED));
                    }
                });
            });

            ui.add_space(6.0);

            // Row 2: Folder Pickers + Quick Library Switcher
            ui.columns(2, |cols| {
                let mut picked_watch = self.config.watch_dir.clone();
                if folder_picker_row(&mut cols[0], "Watch Folder (Downloads):", &mut picked_watch) {
                    if let Some(new_watch) = picked_watch {
                        if !self.config.dry_run
                            && !self.config.copy_instead_of_move
                            && !is_watch_dir_acknowledged(&self.config, &new_watch)
                        {
                            let report = inspect_watch_folder_safety(
                                &new_watch,
                                self.config.output_dir.as_deref(),
                            );
                            if report.is_risky() {
                                self.pending_watch_safety = Some(PendingWatchSafety {
                                    report,
                                    target_watch_dir: new_watch,
                                    start_scan_after: false,
                                    enable_auto_watch_after: false,
                                    confirmed_risk: false,
                                });
                            } else {
                                self.config.watch_dir = Some(new_watch);
                                config_changed = true;
                            }
                        } else {
                            self.config.watch_dir = Some(new_watch);
                            config_changed = true;
                        }
                    }
                }

                cols[1].add_enabled_ui(!self.is_scanning, |ui| {
                    let mut picked_output = self.config.output_dir.clone();
                    if folder_picker_row(ui, "Output Folder (Sorted Library):", &mut picked_output) {
                        if let Some(new_out) = picked_output {
                            let is_same = self
                                .config
                                .output_dir
                                .as_deref()
                                .is_some_and(|cur| normalize_db_path(cur) == normalize_db_path(&new_out));
                            if !is_same {
                                if self.config.output_dir.is_none() {
                                    self.config.output_dir = Some(new_out);
                                    self.config.ensure_default_library_profile();
                                    config_changed = true;
                                } else {
                                    self.config.ensure_default_library_profile();
                                    match self.config.output_switch_behavior {
                                        OutputSwitchBehavior::KeepCurrentDatabase => {
                                            self.config.output_dir = Some(new_out);
                                            config_changed = true;
                                        }
                                        OutputSwitchBehavior::SeparateLibraryPerFolder => {
                                            self.switch_to_library_for_output(&new_out, false, true);
                                        }
                                        OutputSwitchBehavior::AskEveryTime => {
                                            let existing_profile = self
                                                .config
                                                .find_profile_by_output_dir(&new_out)
                                                .map(|p| {
                                                    let db_p = AppConfig::db_path_for_profile(p);
                                                    let cnt = CatalogDb::quick_track_count_for_db_file(&db_p);
                                                    (p.id.clone(), p.name.clone(), cnt)
                                                });
                                            self.pending_output_switch = Some(PendingOutputSwitch {
                                                target_output_dir: new_out,
                                                existing_profile,
                                                rescan_on_create: true,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if self.config.library_profiles.len() >= 2 {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Active Library:").size(11.5).color(TEXT_MUTED));
                            let active_name = self
                                .config
                                .library_profiles
                                .iter()
                                .find(|p| p.id == self.config.active_library_id)
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| "Default Library".to_string());
                            let mut switch_target: Option<String> = None;
                            egui::ComboBox::from_id_salt("quick_library_switcher")
                                .selected_text(format!("📚 {active_name}"))
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for p in &self.config.library_profiles {
                                        let selected = p.id == self.config.active_library_id;
                                        if ui
                                            .selectable_label(
                                                selected,
                                                format!("{}  ({})", p.name, p.output_dir.display()),
                                            )
                                            .clicked()
                                            && !selected
                                        {
                                            switch_target = Some(p.id.clone());
                                        }
                                    }
                                });
                            if let Some(pid) = switch_target {
                                self.switch_to_profile(&pid);
                            }
                        });
                    }
                });
            });
        });

        if config_changed {
            if self.config.remember_watch_dir_per_library {
                let w = self.config.watch_dir.clone();
                if let Some(cur) = self
                    .config
                    .library_profiles
                    .iter_mut()
                    .find(|p| p.id == self.config.active_library_id)
                {
                    cur.watch_dir = w;
                }
            }
            self.refresh_scanned_history_count();
            self.engine
                .send(EngineCommand::UpdateConfig(self.config.clone()));
        }
    }

    fn render_telemetry_strip(&mut self, ui: &mut Ui) {
        // Expire transient "New Files Detected" badge after 12s when no downloads are still waiting
        let mut show_new_files = !self.waiting_download_names.is_empty();
        if !show_new_files {
            if let Some(seen) = self.new_files_seen_at {
                if seen.elapsed() < Duration::from_secs(12) && self.new_files_count > 0 {
                    show_new_files = true;
                } else {
                    self.new_files_count = 0;
                    self.new_files_seen_at = None;
                }
            }
        }

        let has_telemetry = show_new_files
            || self.output_disk.is_some()
            || self.watch_disk.is_some()
            || !self.pending_zips.is_empty()
            || self.low_disk_pause_msg.is_some()
            || self.last_error.is_some();

        if !has_telemetry {
            return;
        }

        ui.add_space(4.0);
        card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // 1. Pulsing New Files Detected badge
                if show_new_files {
                    let t = ui.input(|i| i.time);
                    let pulse = ((t * 4.0).sin() * 0.5 + 0.5) as f32;
                    let dot_alpha = (120.0 + pulse * 135.0) as u8;
                    let dot_color = Color32::from_rgba_unmultiplied(52, 211, 153, dot_alpha);

                    let msg = if self.waiting_download_names.is_empty() {
                        format!("{} new file(s) detected", self.new_files_count)
                    } else {
                        format!(
                            "{} file(s) waiting to finish downloading…",
                            self.waiting_download_names.len()
                        )
                    };

                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 4.5, dot_color);
                        let resp = ui.label(
                            RichText::new(msg)
                                .strong()
                                .color(if self.waiting_download_names.is_empty() {
                                    ACCENT_EMERALD
                                } else {
                                    ACCENT_AMBER
                                }),
                        );
                        if !self.waiting_download_names.is_empty() {
                            resp.on_hover_text(self.waiting_download_names.join("\n"));
                        }
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(90));
                    ui.separator();
                }

                // 2. Disk Space Health Gauges
                if let Some(ref d) = self.output_disk {
                    render_disk_gauge(ui, "Output Drive", d);
                }
                if let Some(ref wd) = self.watch_disk {
                    let same_drive = self
                        .output_disk
                        .as_ref()
                        .is_some_and(|od| od.mount_point == wd.mount_point);
                    if !same_drive {
                        ui.separator();
                        render_disk_gauge(ui, "Watch Drive", wd);
                    }
                }

                // 3. Mute Indicator & Ambiguous / Pending ZIP Cleanup Alert Pills
                if self.audio.is_muted()
                    || !self.pending_zips.is_empty()
                    || !self.ambiguous_zips.is_empty()
                {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.pending_zips.is_empty()
                            && ui
                                .button(
                                    RichText::new(format!(
                                        "📦 {} ZIP(s) verified - Review & Delete",
                                        self.pending_zips.len()
                                    ))
                                    .strong()
                                    .color(ACCENT_AMBER),
                                )
                                .clicked()
                        {
                            self.active_tab = ActiveTab::ZipCleanup;
                        }
                        if !self.ambiguous_zips.is_empty()
                            && ui
                                .button(
                                    RichText::new(format!(
                                        "❓ {} ZIP(s) need classification",
                                        self.ambiguous_zips.len()
                                    ))
                                    .strong()
                                    .color(ACCENT_RED),
                                )
                                .clicked()
                        {
                            self.active_tab = ActiveTab::ZipCleanup;
                        }
                        if self.audio.is_muted()
                            && ui
                                .button(
                                    RichText::new("🔇 Muted (M)")
                                        .strong()
                                        .color(ACCENT_AMBER),
                                )
                                .on_hover_text("Click or press M to unmute preview audio")
                                .clicked()
                        {
                            self.audio.toggle_mute();
                        }
                    });
                }
            });

            if let Some(ref warn_msg) = self.low_disk_pause_msg {
                ui.add_space(4.0);
                ui.label(RichText::new(warn_msg).strong().color(ACCENT_RED));
            }

            if let Some(ref err) = self.last_error.clone() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Error: {err}")).color(ACCENT_RED));
                    if ui.small_button("Dismiss").clicked() {
                        self.last_error = None;
                    }
                });
            }
        });
    }

    fn render_nav_tabs(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        egui::Frame::none()
            .fill(BG_SURFACE)
            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
            .rounding(egui::Rounding::same(8.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    tab_btn(ui, &mut self.active_tab, ActiveTab::Dashboard, "Dashboard");
                    tab_btn(ui, &mut self.active_tab, ActiveTab::Library, "LIBRARY");

                    let zip_badge_count = self.pending_zips.len() + self.ambiguous_zips.len();
                    let zip_label = if zip_badge_count == 0 {
                        "ZIP Cleanup".to_string()
                    } else {
                        format!("ZIP Cleanup ({zip_badge_count})")
                    };
                    tab_btn(ui, &mut self.active_tab, ActiveTab::ZipCleanup, &zip_label);

                    let regene_label = if self.regene_counts.pending > 0 {
                        format!("Re-genre Lab ({})", self.regene_counts.pending)
                    } else {
                        "Re-genre Lab".to_string()
                    };
                    tab_btn(ui, &mut self.active_tab, ActiveTab::ReGenre, &regene_label);

                    let ai_label = if self.ai_counts.likely_ai > 0 {
                        format!("AI Detector ({})", self.ai_counts.likely_ai)
                    } else {
                        "AI Detector".to_string()
                    };
                    tab_btn(ui, &mut self.active_tab, ActiveTab::AiDetector, &ai_label);
                });
            });
        ui.add_space(8.0);
    }

    fn render_first_run_disclaimer_modal(&mut self, ctx: &egui::Context) {
        let needs_accept = self.config.disclaimer_accepted_version < CURRENT_DISCLAIMER_VERSION;
        if !needs_accept && !self.force_show_disclaimer {
            return;
        }

        egui::Window::new("⚠ Important: Read Before Using MuzJetter")
            .collapsible(false)
            .resizable(false)
            .fixed_size([560.0, 0.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("MuzJetter is NOT a replacement for Rekordbox, Serato, Traktor, Engine DJ, or Apple Music.")
                        .strong()
                        .size(14.0)
                        .color(ACCENT_AMBER),
                );
                ui.add_space(6.0);

                egui::Frame::none()
                    .fill(BG_ELEVATED)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("• Designed strictly as an incoming Downloads staging & genre-sorting tool, not for managing an already-indexed DJ library.")
                                .size(12.5)
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("• By default, loose audio tracks are MOVED out of your Watch Folder into <Output Folder>\\<Genre>\\. Pointing it at an existing music library will relocate your files and require re-finding/relocating missing tracks in Rekordbox, Serato, Traktor, etc.")
                                .size(12.5)
                                .color(ACCENT_RED),
                        );
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("• Want zero changes to your source files? Enable Copy Mode below (keeps originals untouched) or use Dry Run to preview safely first. Always keep backups of important libraries.")
                                .size(12.5)
                                .color(TEXT_MUTED),
                        );
                    });

                ui.add_space(8.0);
                ui.checkbox(
                    &mut self.disclaimer_start_copy_mode,
                    "Enable Copy Mode (non-destructive: copy loose tracks instead of moving originals)",
                );
                ui.checkbox(
                    &mut self.disclaimer_checked,
                    "I understand that MuzJetter moves files out of the Watch Folder by default, can break existing DJ software links if pointed at an indexed library, and I use this app at my own risk.",
                );

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(self.disclaimer_checked, |ui| {
                        if ui
                            .button(
                                RichText::new("I Understand - Accept & Continue")
                                    .strong()
                                    .color(ACCENT_EMERALD),
                            )
                            .clicked()
                        {
                            self.config.disclaimer_accepted_version = CURRENT_DISCLAIMER_VERSION;
                            self.config.copy_instead_of_move = self.disclaimer_start_copy_mode;
                            self.force_show_disclaimer = false;
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                    });
                    if !needs_accept && ui.button("Close").clicked() {
                        self.force_show_disclaimer = false;
                    }
                });
            });
    }

    fn render_watch_safety_modal(&mut self, ctx: &egui::Context) {
        let Some(mut pending) = self.pending_watch_safety.take() else {
            return;
        };

        let mut keep_open = true;
        let is_high = pending.report.risk_level == RiskLevel::High;
        let title_col = if is_high { ACCENT_RED } else { ACCENT_AMBER };

        egui::Window::new("⚠ Existing DJ / Music Library Warning")
            .collapsible(false)
            .resizable(false)
            .fixed_size([600.0, 0.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Watch Folder: {}",
                        pending.target_watch_dir.display()
                    ))
                    .strong()
                    .color(ACCENT_CYAN),
                );
                ui.label(
                    RichText::new(
                        "This folder looks like an existing DJ or music library. Moving files out of it may break playlists, cue points, and file paths in Rekordbox / Serato / Traktor / Apple Music.",
                    )
                    .size(12.5)
                    .color(title_col),
                );
                ui.add_space(6.0);

                egui::Frame::none()
                    .fill(BG_ELEVATED)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!(
                                "Detected signals ({} audio files, {} ZIPs found):",
                                pending.report.audio_file_count, pending.report.zip_file_count
                            ))
                            .strong()
                            .size(12.0),
                        );
                        ui.add_space(4.0);
                        for f in &pending.report.findings {
                            ui.horizontal_wrapped(|ui| {
                                let (sev_lbl, sev_col) = match f.severity {
                                    RiskLevel::High => ("HIGH RISK", ACCENT_RED),
                                    RiskLevel::Caution => ("CAUTION", ACCENT_AMBER),
                                    RiskLevel::Safe => ("INFO", ACCENT_CYAN),
                                };
                                status_pill(ui, sev_lbl, sev_col);
                                ui.label(
                                    RichText::new(format!("{}: {}", f.category, f.detail))
                                        .size(12.0)
                                        .color(TEXT_PRIMARY),
                                );
                            });
                        }
                    });

                ui.add_space(8.0);
                ui.checkbox(
                    &mut pending.confirmed_risk,
                    "I understand that Move Mode relocates files and may require re-linking tracks in my DJ software",
                );
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(
                            RichText::new("Cancel & Pick Another Folder (Recommended)")
                                .strong()
                                .color(ACCENT_EMERALD),
                        )
                        .clicked()
                    {
                        keep_open = false;
                    }

                    if ui
                        .button(
                            RichText::new("Use Copy Mode (Keep Originals Safe)")
                                .strong()
                                .color(ACCENT_CYAN),
                        )
                        .clicked()
                    {
                        self.config.copy_instead_of_move = true;
                        self.config.watch_dir = Some(pending.target_watch_dir.clone());
                        if pending.enable_auto_watch_after {
                            self.config.instant_watch_enabled = true;
                        }
                        let norm = normalize_db_path(&pending.target_watch_dir);
                        if !self.config.acknowledged_watch_dirs.contains(&norm) {
                            self.config.acknowledged_watch_dirs.push(norm);
                        }
                        self.refresh_scanned_history_count();
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                        if pending.start_scan_after {
                            self.engine.send(EngineCommand::ScanNow {
                                dry_run_override: None,
                            });
                        }
                        keep_open = false;
                    }

                    if ui
                        .button(RichText::new("Switch to Dry Run Preview").color(ACCENT_AMBER))
                        .clicked()
                    {
                        self.config.dry_run = true;
                        self.config.watch_dir = Some(pending.target_watch_dir.clone());
                        if pending.enable_auto_watch_after {
                            self.config.instant_watch_enabled = true;
                        }
                        self.refresh_scanned_history_count();
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                        if pending.start_scan_after {
                            self.engine.send(EngineCommand::ScanNow {
                                dry_run_override: Some(true),
                            });
                        }
                        keep_open = false;
                    }

                    ui.add_enabled_ui(pending.confirmed_risk, |ui| {
                        if ui
                            .button(RichText::new("Proceed in Move Mode Anyway").color(ACCENT_RED))
                            .clicked()
                        {
                            self.config.watch_dir = Some(pending.target_watch_dir.clone());
                            if pending.enable_auto_watch_after {
                                self.config.instant_watch_enabled = true;
                            }
                            let norm = normalize_db_path(&pending.target_watch_dir);
                            if !self.config.acknowledged_watch_dirs.contains(&norm) {
                                self.config.acknowledged_watch_dirs.push(norm);
                            }
                            self.refresh_scanned_history_count();
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                            if pending.start_scan_after {
                                self.engine.send(EngineCommand::ScanNow {
                                    dry_run_override: None,
                                });
                            }
                            keep_open = false;
                        }
                    });
                });
            });

        if keep_open {
            self.pending_watch_safety = Some(pending);
        }
    }

    fn clear_view_selections(&mut self) {
        self.zip_state.selection.clear_checked();
        self.zip_state.selection.clear_highlight();
        self.zip_state.confirm_permanent_ids = None;
        self.library_state.selection.clear_checked();
        self.library_state.selection.clear_highlight();
        self.library_state.confirm_permanent_ids = None;
        self.library_state.assign_target_track_ids.clear();
        self.ai_state.selection.clear_checked();
        self.ai_state.selection.clear_highlight();
        self.ai_state.confirm_permanent_ids = None;
        self.playlist_state.reset_for_library_switch();
    }

    fn switch_to_library_for_output(
        &mut self,
        output_dir: &Path,
        reset_db: bool,
        rescan_after: bool,
    ) {
        self.audio.stop();
        self.clear_view_selections();
        let profile = self.config.activate_profile_for_output_dir(output_dir);
        let db_path = AppConfig::db_path_for_profile(&profile);
        self.last_summary_text = Some(format!("Library: {}", profile.name));
        self.engine.send(EngineCommand::SwitchLibrary {
            new_config: self.config.clone(),
            db_path,
            reset_db,
            rescan_after,
        });
    }

    fn switch_to_profile(&mut self, profile_id: &str) {
        let Some(target_dir) = self
            .config
            .library_profiles
            .iter()
            .find(|p| p.id == profile_id)
            .map(|p| p.output_dir.clone())
        else {
            return;
        };
        self.switch_to_library_for_output(&target_dir, false, true);
    }

    fn render_output_switch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut pending) = self.pending_output_switch.take() else {
            return;
        };
        let mut keep_open = true;

        egui::Window::new("Output Folder Changed")
            .collapsible(false)
            .resizable(false)
            .fixed_size([560.0, 0.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "New Output Folder: {}",
                        pending.target_output_dir.display()
                    ))
                    .strong()
                    .color(ACCENT_CYAN),
                );
                ui.add_space(4.0);

                if let Some((ref _pid, ref pname, count_opt)) = pending.existing_profile {
                    let count_str = count_opt
                        .map(|n| format!("{n} track(s) indexed"))
                        .unwrap_or_else(|| "saved database".to_string());
                    ui.label(
                        RichText::new(format!(
                            "MuzJetter already has a remembered library profile \"{pname}\" ({count_str}) for this folder. How would you like to proceed?"
                        ))
                        .size(12.5)
                        .color(TEXT_PRIMARY),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(
                                RichText::new("📂 Load Saved Library for This Folder (Recommended)")
                                    .strong()
                                    .color(ACCENT_EMERALD),
                            )
                            .clicked()
                        {
                            self.switch_to_library_for_output(
                                &pending.target_output_dir,
                                false,
                                true,
                            );
                            keep_open = false;
                        }
                        if ui
                            .button(
                                RichText::new("➕ Keep Current Database & Add to It")
                                    .color(ACCENT_CYAN),
                            )
                            .clicked()
                        {
                            self.config.output_dir = Some(pending.target_output_dir.clone());
                            self.refresh_scanned_history_count();
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                            keep_open = false;
                        }
                        if ui
                            .button(
                                RichText::new("✨ Start Fresh (Reset This Folder's DB)")
                                    .color(ACCENT_AMBER),
                            )
                            .clicked()
                        {
                            self.switch_to_library_for_output(
                                &pending.target_output_dir,
                                true,
                                false,
                            );
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                } else {
                    ui.label(
                        RichText::new(
                            "Would you like to create a separate clean database for this Output Folder, or keep your currently loaded database and add tracks to it?",
                        )
                        .size(12.5)
                        .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.checkbox(
                        &mut pending.rescan_on_create,
                        "Scan & index existing audio files inside this new Output Folder",
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(
                                RichText::new("✨ Create New Library Database (Recommended)")
                                    .strong()
                                    .color(ACCENT_EMERALD),
                            )
                            .clicked()
                        {
                            self.switch_to_library_for_output(
                                &pending.target_output_dir,
                                false,
                                pending.rescan_on_create,
                            );
                            keep_open = false;
                        }
                        if ui
                            .button(
                                RichText::new("➕ Keep Current Database & Add to It")
                                    .color(ACCENT_CYAN),
                            )
                            .clicked()
                        {
                            self.config.output_dir = Some(pending.target_output_dir.clone());
                            self.refresh_scanned_history_count();
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                }
            });

        if keep_open {
            self.pending_output_switch = Some(pending);
        }
    }
}

impl eframe::App for MuzJetterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.theme_applied {
            apply_studio_theme(ctx);
            self.theme_applied = true;
        }

        self.audio.poll();
        if let Some(err) = self.audio.take_error() {
            self.last_error = Some(err);
        }
        self.pump_engine_events();

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_top_controls(ui);
            self.render_telemetry_strip(ui);
            ui.add_space(4.0);
            render_active_tasks_drawer(ui, &self.tasks, self.is_scanning, &self.engine);
            self.render_nav_tabs(ui);

            match self.active_tab {
                ActiveTab::Dashboard => {
                    let action = render_dashboard(
                        ui,
                        &self.config,
                        &self.stats,
                        &self.genres,
                        self.legacy_root_genre_count,
                        self.errored_zip_count,
                        &self.activity,
                        &mut self.activity_filter,
                        &self.engine,
                    );
                    match action {
                        DashboardAction::None => {}
                        DashboardAction::OpenGenresInLibrary(genres) => {
                            self.library_state.filter = muz_core::TrackFilter::Sorted;
                            self.library_state.genre_filters = genres.into_iter().collect();
                            self.library_state.exclude_genre_filters = false;
                            self.refresh_tracks_only();
                            self.active_tab = ActiveTab::Library;
                        }
                        DashboardAction::OpenLibraryFilter(f) => {
                            self.library_state.filter = f;
                            self.library_state.genre_filters.clear();
                            self.library_state.exclude_genre_filters = false;
                            self.refresh_tracks_only();
                            self.active_tab = ActiveTab::Library;
                        }
                        DashboardAction::OpenZipCleanup => {
                            self.active_tab = ActiveTab::ZipCleanup;
                        }
                        DashboardAction::OpenReGenreForGenre(genre) => {
                            self.regene_state.scope = ReGenreScope::Genre(genre);
                            self.active_tab = ActiveTab::ReGenre;
                        }
                        DashboardAction::OpenAiDetectForGenre(genre) => {
                            self.ai_state.scope = ReGenreScope::Genre(genre);
                            self.active_tab = ActiveTab::AiDetector;
                        }
                        DashboardAction::ToggleGroupByFamily => {
                            self.config.group_genres_by_family =
                                !self.config.group_genres_by_family;
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                        DashboardAction::TidyOutputFolders => {
                            self.audio.stop();
                            self.engine.send(EngineCommand::TidyOutputFolders);
                        }
                        DashboardAction::ClearActivityLog => {
                            self.engine.send(EngineCommand::ClearActivityLog);
                        }
                    }
                }
                ActiveTab::ZipCleanup => {
                    render_zip_cleanup(
                        ui,
                        &self.config,
                        &self.ambiguous_zips,
                        &self.pending_zips,
                        &mut self.zip_state,
                        &self.engine,
                    );
                }
                ActiveTab::Library => {
                    let is_rescanning_db = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::RescanningDb));
                    let is_exporting_playlist = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::ExportingPlaylist));
                    let panel_was_open = self.config.playlist_panel_open;
                    let mut panel_cfg_changed = false;
                    let mut reload_playlists = false;

                    if panel_was_open {
                        egui::SidePanel::right("library_playlist_panel")
                            .resizable(true)
                            .default_width(350.0)
                            .min_width(280.0)
                            .max_width(540.0)
                            .show_inside(ui, |ui| {
                                let p_out = render_playlist_panel(
                                    ui,
                                    &mut self.config,
                                    &self.db,
                                    &self.playlists,
                                    &self.playlist_draft_tracks,
                                    is_exporting_playlist,
                                    &mut self.playlist_state,
                                    &mut self.audio,
                                    &self.engine,
                                );
                                panel_cfg_changed |= p_out.config_changed;
                                reload_playlists |= p_out.reload_playlists;
                            });
                    }

                    let active_set_name = self.playlist_state.active_name.clone();
                    let outcome = if panel_was_open {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::none())
                            .show_inside(ui, |ui| {
                                render_library(
                                    ui,
                                    &mut self.config,
                                    &self.tracks,
                                    &self.genres,
                                    &self.ai_badges,
                                    is_rescanning_db,
                                    &active_set_name,
                                    &mut self.library_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            })
                            .inner
                    } else {
                        render_library(
                            ui,
                            &mut self.config,
                            &self.tracks,
                            &self.genres,
                            &self.ai_badges,
                            is_rescanning_db,
                            &active_set_name,
                            &mut self.library_state,
                            &mut self.audio,
                            &self.engine,
                        )
                    };

                    if outcome.toggle_playlist_panel {
                        self.config.playlist_panel_open = !self.config.playlist_panel_open;
                        panel_cfg_changed = true;
                    }
                    if !outcome.add_to_playlist_ids.is_empty() {
                        let (added, skipped) =
                            self.playlist_state.add_tracks(&outcome.add_to_playlist_ids);
                        let msg = match (added, skipped) {
                            (0, _) => "Track(s) already in current set".to_string(),
                            (a, 0) => format!("Added {a} track(s) to set"),
                            (a, s) => format!("Added {a} track(s) ({s} already in set)"),
                        };
                        self.playlist_state.status_banner = Some(msg);
                        if !self.config.playlist_panel_open {
                            self.config.playlist_panel_open = true;
                            panel_cfg_changed = true;
                        }
                        reload_playlists = true;
                    }
                    if outcome.config_changed || panel_cfg_changed {
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                    }
                    if outcome.query_changed {
                        self.refresh_tracks_only();
                    }
                    if reload_playlists {
                        self.refresh_playlists_only();
                    }
                }
                ActiveTab::Settings => {
                    let is_rescanning_db = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::RescanningDb));
                    if render_settings(
                        ui,
                        &mut self.config,
                        &mut self.settings_state,
                        self.scanned_history_count,
                        self.legacy_root_genre_count,
                        is_rescanning_db,
                        !self.is_scanning,
                        &mut self.audio,
                        &self.engine,
                    ) {
                        self.refresh_catalog_views();
                    }
                    if self.settings_state.tidy_folders_requested {
                        self.settings_state.tidy_folders_requested = false;
                        self.audio.stop();
                        self.engine.send(EngineCommand::TidyOutputFolders);
                    }
                    if let Some(pid) = self.settings_state.switch_library_id_requested.take() {
                        if !self.is_scanning {
                            self.switch_to_profile(&pid);
                        }
                    }
                    if self.settings_state.open_safety_modal_requested {
                        self.settings_state.open_safety_modal_requested = false;
                        self.disclaimer_checked =
                            self.config.disclaimer_accepted_version >= CURRENT_DISCLAIMER_VERSION;
                        self.disclaimer_start_copy_mode = self.config.copy_instead_of_move;
                        self.force_show_disclaimer = true;
                    }
                }
                ActiveTab::ReGenre => {
                    if render_regene_tab(
                        ui,
                        &self.config,
                        self.regene_model_installed,
                        self.is_scanning || !self.tasks.is_empty(),
                        &self.regene_counts,
                        &self.regene_proposals,
                        &self.genres,
                        &mut self.regene_state,
                        &mut self.audio,
                        &self.engine,
                    ) {
                        self.refresh_regene_only();
                    }
                }
                ActiveTab::AiDetector => {
                    if render_ai_detect_tab(
                        ui,
                        &self.config,
                        self.ai_model_installed,
                        self.is_scanning || !self.tasks.is_empty(),
                        &self.ai_counts,
                        &self.ai_rows,
                        &self.genres,
                        &mut self.ai_state,
                        &mut self.audio,
                        &self.engine,
                    ) {
                        self.refresh_ai_only();
                    }
                }
            }
        });

        self.render_first_run_disclaimer_modal(ctx);
        self.render_watch_safety_modal(ctx);
        self.render_output_switch_modal(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.audio.shutdown();
        self.engine.shutdown(Duration::from_secs(2));
    }
}

fn folder_picker_row(ui: &mut Ui, label: &str, slot: &mut Option<PathBuf>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(TEXT_MUTED));
        let display = slot
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Not selected…".to_string());
        ui.label(
            RichText::new(display)
                .size(12.0)
                .color(if slot.is_some() {
                    TEXT_PRIMARY
                } else {
                    ACCENT_AMBER
                }),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(ref path) = slot {
                if ui.small_button("📁").on_hover_text("Open in Explorer").clicked() {
                    open_in_explorer(path);
                }
            }
            if ui.small_button("Browse…").clicked() {
                let mut dialog = rfd::FileDialog::new();
                if let Some(ref current) = slot {
                    if current.exists() {
                        dialog = dialog.set_directory(current);
                    }
                }
                if let Some(picked) = dialog.pick_folder() {
                    *slot = Some(picked);
                    changed = true;
                }
            }
        });
    });
    changed
}

fn render_disk_gauge(ui: &mut Ui, label: &str, status: &DiskStatus) {
    let used_frac = if status.total_bytes > 0 {
        1.0 - (status.available_bytes as f32 / status.total_bytes as f32)
    } else {
        0.0
    };
    let color = match status.health {
        DiskHealth::Ok => ACCENT_EMERALD,
        DiskHealth::Warning => ACCENT_AMBER,
        DiskHealth::Critical => ACCENT_RED,
    };
    let tag = match status.health {
        DiskHealth::Ok => "",
        DiskHealth::Warning => " (Low)",
        DiskHealth::Critical => " (CRITICAL)",
    };

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!(
                "{} [{}]: {:.1} GB free{tag}",
                label, status.mount_point, status.available_gb
            ))
            .size(12.0)
            .color(color),
        );
        ui.add(
            ProgressBar::new(used_frac.clamp(0.0, 1.0))
                .fill(color)
                .desired_width(80.0)
                .desired_height(10.0),
        );
    });
}

fn tab_btn(ui: &mut Ui, current: &mut ActiveTab, target: ActiveTab, label: &str) {
    let selected = *current == target;
    let inactive_color = match target {
        ActiveTab::Library => ACCENT_LIME,
        ActiveTab::ZipCleanup => ACCENT_ORANGE,
        ActiveTab::ReGenre => ACCENT_PURPLE,
        ActiveTab::AiDetector => ACCENT_PINK,
        _ => TEXT_PRIMARY,
    };
    if styled_tab_button(ui, selected, label, inactive_color).clicked() {
        *current = target;
    }
}
