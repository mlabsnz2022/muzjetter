use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Color32, ProgressBar, RichText, Ui};
use muz_core::{
    count_files_in_dir, count_legacy_root_genre_folders, inspect_watch_folder_safety,
    is_ai_detector_model_installed, is_model_installed, is_watch_dir_acknowledged,
    normalize_db_path, ActivityRecord, AiDetectionCounts, AiDetectionRow, AiVerdict,
    AmbiguousZipRecord, AppConfig, AppTheme, ButtonAccentPreset, CatalogDb, DashboardStats,
    DiskHealth, DiskStatus, DuplicateScanReport, EngineCommand, EngineEvent, EngineHandle,
    GenreCount, HistorySnapshot, LibraryMode, OutputSwitchBehavior, PendingZipRecord,
    PlaylistSummary, ReGenreCounts, ReGenreProposalRow, ReGenreScope, RiskLevel, SonicMapPoint,
    TaskKind, TaskProgress, TrackFilter, TrackRecord, UndoEntry, UndoOp, UpdateCheckOutcome,
    UpdateInfo, WatchFolderSafetyReport, CURRENT_DISCLAIMER_VERSION, CURRENT_TOUR_VERSION,
};

use crate::audio::{format_mm_ss, AudioPlayer, PlaybackSource};
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_purple, accent_red, apply_theme,
    apply_ui_preferences, bg_elevated, bg_surface, border_subtle, format_bytes, full_width_card,
    is_set_builder_focused, palette, primary_nav_tab_icon_button, render_playhead_scrubber,
    render_volume_knob, responsive_split_bar, restore_ctrl_wheel_zoom_flag, set_set_builder_focused,
    status_pill, text_muted, text_on_accent, text_on_primary_accent, text_primary, tint_surface,
    toolbar_wrapped, ui_icon_button, NavTabIcon, UiIcon,
};
use crate::views::ai_detect_tab::{render_ai_detect_tab, AiDetectViewState};
use crate::views::dashboard::{
    open_in_explorer, render_dashboard, DashboardAction, DashboardViewState,
};
use crate::views::genre_ui::genre_color;
use crate::views::help::{
    open_uri_or_path, render_help_drawer, render_tour_overlay, ActiveTour, HelpAction,
    HelpViewState, TourAnchor, TourAnchors, TourTrack,
};
use crate::views::library::{
    open_tag_editor, render_shared_tag_editor_modal, render_library, LibraryViewState,
    TagEditorState,
};
use crate::views::playlist::{
    append_tracks_to_playlist_with_undo, digit_slot_for_key, playlist_display_color,
    render_playlist_panel, render_track_drag_ghost, PlaylistPanelOutcome, PlaylistViewState,
};
use crate::views::selection::MultiSelectState;
use crate::views::regene_tab::{render_regene_tab, ReGenreViewState};
use crate::views::settings::{render_settings, SettingsViewState};
use crate::views::sonic_map::{render_sonic_map, SonicMapViewState};
use crate::views::tasks::{
    render_inline_tasks_strip, task_kind_key, INLINE_TASK_STRIP_HEIGHT,
};
use crate::views::zip_cleanup::{render_zip_cleanup, ZipCleanupState};

const DUAL_RIGHT_PANEL_MIN_WIDTH: f32 = 1280.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Dashboard,
    Library,
    SonicMap,
    ZipCleanup,
    Settings,
    ReGenre,
    AiDetector,
}

pub struct MuzJetterApp {
    config: AppConfig,
    db: CatalogDb,
    engine: EngineHandle,
    active_tab: ActiveTab,
    previous_tab_before_settings: ActiveTab,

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
    sonic_map_points: Vec<SonicMapPoint>,
    sonic_map_coverage: (usize, usize),
    duplicate_report: Option<DuplicateScanReport>,
    legacy_root_genre_count: usize,
    errored_zip_count: usize,

    // View states
    activity_filter: String,
    activity_focus_search_requested: bool,
    dashboard_state: DashboardViewState,
    zip_state: ZipCleanupState,
    library_state: LibraryViewState,
    playlist_state: PlaylistViewState,
    settings_state: SettingsViewState,
    regene_state: ReGenreViewState,
    ai_state: AiDetectViewState,
    sonic_map_state: SonicMapViewState,
    help_state: HelpViewState,
    tour_anchors: TourAnchors,
    audio: AudioPlayer,
    applied_theme: Option<AppTheme>,
    applied_button_accent: Option<(ButtonAccentPreset, [u8; 3])>,
    applied_show_tooltips: Option<bool>,
    applied_list_text_size: Option<f32>,
    applied_needle_drop_percent: Option<u8>,
    now_playing_track_id: Option<i64>,
    now_playing_track: Option<TrackRecord>,
    now_playing_playlist_new_name: String,
    now_playing_tag_editor: Option<TagEditorState>,
    history: HistorySnapshot,
    history_popover_open: bool,

    // First-run onboarding, firewall ONNX setup, auto-updater & DJ library safety guard
    disclaimer_checked: bool,
    disclaimer_start_copy_mode: bool,
    disclaimer_start_tour: bool,
    force_show_disclaimer: bool,
    pending_watch_safety: Option<PendingWatchSafety>,
    pending_output_switch: Option<PendingOutputSwitch>,
    onnx_setup_modal_open: bool,
    onnx_setup_downloading: bool,
    onnx_setup_error: Option<String>,
    startup_update_check_sent: bool,
    checking_for_updates: bool,
    available_update: Option<UpdateInfo>,
    update_modal_open: bool,
    update_installing: bool,
    update_status_msg: Option<String>,
    update_error_msg: Option<String>,
    pending_restart_exe: Option<PathBuf>,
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
        let mut audio = AudioPlayer::new(config.audio_output_device.clone(), config.audio_volume);
        audio.set_needle_drop_percent(config.needle_drop_percent);
        let disclaimer_start_copy_mode = config.copy_instead_of_move;
        let disclaimer_start_tour = config.tour_completed_version < CURRENT_TOUR_VERSION;
        let regene_model_installed = is_model_installed();
        let ai_model_installed = is_ai_detector_model_installed();
        let onnx_setup_modal_open =
            (!regene_model_installed || !ai_model_installed) && !config.onnx_setup_prompt_dismissed;

        let mut app = Self {
            config,
            db,
            engine,
            active_tab: ActiveTab::Dashboard,
            previous_tab_before_settings: ActiveTab::Dashboard,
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
            regene_model_installed,
            regene_counts: ReGenreCounts::default(),
            regene_proposals: Vec::new(),
            ai_model_installed,
            ai_counts: AiDetectionCounts::default(),
            ai_rows: Vec::new(),
            ai_badges: HashMap::new(),
            playlists: Vec::new(),
            playlist_draft_tracks: Vec::new(),
            sonic_map_points: Vec::new(),
            sonic_map_coverage: (0, 0),
            duplicate_report: None,
            legacy_root_genre_count: 0,
            errored_zip_count: 0,
            activity_filter: String::new(),
            activity_focus_search_requested: false,
            dashboard_state: DashboardViewState::default(),
            zip_state: ZipCleanupState::default(),
            library_state: LibraryViewState::default(),
            playlist_state: PlaylistViewState::default(),
            settings_state: SettingsViewState::default(),
            regene_state: ReGenreViewState::default(),
            ai_state: AiDetectViewState::default(),
            sonic_map_state: SonicMapViewState::default(),
            help_state: HelpViewState::default(),
            tour_anchors: TourAnchors::default(),
            audio,
            applied_theme: None,
            applied_button_accent: None,
            applied_show_tooltips: None,
            applied_list_text_size: None,
            applied_needle_drop_percent: None,
            now_playing_track_id: None,
            now_playing_track: None,
            now_playing_playlist_new_name: String::new(),
            now_playing_tag_editor: None,
            history: HistorySnapshot::default(),
            history_popover_open: false,
            disclaimer_checked: false,
            disclaimer_start_copy_mode,
            disclaimer_start_tour,
            force_show_disclaimer: false,
            pending_watch_safety: None,
            pending_output_switch: None,
            onnx_setup_modal_open,
            onnx_setup_downloading: false,
            onnx_setup_error: None,
            startup_update_check_sent: false,
            checking_for_updates: false,
            available_update: None,
            update_modal_open: false,
            update_installing: false,
            update_status_msg: None,
            update_error_msg: None,
            pending_restart_exe: None,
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
        self.refresh_sonic_map_only();
        self.now_playing_track = self
            .now_playing_track_id
            .and_then(|id| self.db.get_track_by_id(id).ok().flatten());
    }

    fn refresh_sonic_map_only(&mut self) {
        let hide_loops = self.config.hide_loops_in_library;
        self.sonic_map_coverage = self
            .db
            .count_sonic_map_coverage(hide_loops)
            .unwrap_or((0, 0));
        self.sonic_map_points = self
            .db
            .list_sonic_map_points(hide_loops)
            .unwrap_or_default();
    }

    fn refresh_playlists_only(&mut self) {
        self.playlists = self.db.list_playlists().unwrap_or_default();
        if let Some(pid) = self.playlist_state.active_playlist_id {
            if let Some(pl) = self.playlists.iter().find(|p| p.id == pid) {
                if self.playlist_state.active_name != pl.name {
                    self.playlist_state.active_name = pl.name.clone();
                    self.playlist_state.name_edit_buf = pl.name.clone();
                }
                self.playlist_draft_tracks = self.db.get_playlist_tracks(pid).unwrap_or_default();
                self.playlist_state.draft_track_ids =
                    self.playlist_draft_tracks.iter().map(|t| t.id).collect();
                return;
            }
            self.playlist_state.active_playlist_id = None;
            self.playlist_state.draft_track_ids.clear();
            self.playlist_state.auto_loaded = false;
        }
        self.playlist_state
            .ensure_loaded_from_db(&self.db, &self.playlists);
        if let Some(pid) = self.playlist_state.active_playlist_id {
            self.playlist_draft_tracks = self.db.get_playlist_tracks(pid).unwrap_or_default();
            self.playlist_state.draft_track_ids =
                self.playlist_draft_tracks.iter().map(|t| t.id).collect();
        } else {
            self.playlist_draft_tracks = self
                .db
                .get_tracks_by_ids(&self.playlist_state.draft_track_ids)
                .unwrap_or_default();
            if self.playlist_draft_tracks.len() != self.playlist_state.draft_track_ids.len() {
                self.playlist_state.draft_track_ids =
                    self.playlist_draft_tracks.iter().map(|t| t.id).collect();
            }
        }
    }

    fn refresh_regene_only(&mut self) {
        let hide_loops = self.config.hide_loops_in_library;
        if hide_loops
            && self
                .regene_state
                .all_tracks_genre_filter
                .as_deref()
                .is_some_and(|g| g.eq_ignore_ascii_case("loops"))
        {
            self.regene_state.all_tracks_genre_filter = None;
        }
        self.regene_counts = self.db.regene_counts_filtered(hide_loops).unwrap_or_default();
        self.regene_proposals = if self.config.regene_show_all_library_tracks {
            self.db
                .list_all_tracks_with_regene(
                    hide_loops,
                    self.regene_state.all_tracks_genre_filter.as_deref(),
                )
                .unwrap_or_default()
        } else {
            self.db
                .list_regene_proposals(Some(self.regene_state.filter.as_db_filter()))
                .unwrap_or_default()
        };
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
        let mut need_regene_refresh = false;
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
                    if self.active_tab == ActiveTab::Library
                        && self.library_state.filter == TrackFilter::Dupe
                        && !self
                            .tasks
                            .contains_key(&task_kind_key(TaskKind::ScanningDuplicates))
                    {
                        self.engine.send(EngineCommand::ScanLibraryDuplicates {
                            compute_audio_fps: false,
                        });
                    } else {
                        self.duplicate_report = None;
                        self.library_state.dupe_auto_scanned = false;
                    }
                    need_refresh = true;
                }
                EngineEvent::DuplicateScanFinished(report) => {
                    let verified = report.groups.iter().filter(|g| g.is_verified()).count();
                    let review = report.groups.len().saturating_sub(verified);
                    let checked = report.scanned_tracks;
                    let fps = report.computed_audio_fps;
                    self.last_summary_text = Some(if fps > 0 {
                        format!(
                            "Duplicate Scan: {verified} verified dupe(s), {review} possible match(es) across {checked} tracks ({fps} new audio fingerprints)"
                        )
                    } else {
                        format!(
                            "Duplicate Scan: {verified} verified dupe(s), {review} possible match(es) across {checked} tracks"
                        )
                    });
                    self.duplicate_report = Some(report);
                    need_refresh = true;
                }
                EngineEvent::DuplicateResolved(msg) => {
                    self.last_summary_text = Some(msg);
                    if self.duplicate_report.is_some()
                        && !self
                            .tasks
                            .contains_key(&task_kind_key(TaskKind::ScanningDuplicates))
                    {
                        self.engine.send(EngineCommand::ScanLibraryDuplicates {
                            compute_audio_fps: false,
                        });
                    }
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
                EngineEvent::ReGenreProposalUpdated => {
                    need_regene_refresh = true;
                }
                EngineEvent::ReGenreAnalysisFinished(summary) => {
                    self.last_summary_text = Some(format!(
                        "Re-genre: {} analyzed • {} matched • {} flagged",
                        summary.analyzed_count, summary.matched_count, summary.flagged_count
                    ));
                    need_refresh = true;
                }
                EngineEvent::ReGenreApplyFinished { applied, failed } => {
                    let fail_str = if failed > 0 {
                        format!(" • {failed} failed")
                    } else {
                        String::new()
                    };
                    self.last_summary_text = Some(if self.config.is_in_place_mode() {
                        format!(
                            "Re-genre applied: {applied} tag(s) updated in place (0 files moved){fail_str} • In Rekordbox: Reload Tags / Serato: Rescan ID3"
                        )
                    } else {
                        format!("Re-genre applied: {applied} updated{fail_str}")
                    });
                    need_refresh = true;
                }
                EngineEvent::TagEditFinished {
                    updated,
                    failed,
                    in_place,
                } => {
                    let fail_str = if failed > 0 {
                        format!(" • {failed} failed")
                    } else {
                        String::new()
                    };
                    self.last_summary_text = Some(if in_place {
                        format!(
                            "Updated {updated} track tag(s) in place (0 files moved){fail_str} • In Rekordbox: Reload Tags / Serato: Rescan ID3"
                        )
                    } else {
                        format!("Updated {updated} track(s){fail_str}")
                    });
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
                EngineEvent::SonicMapAnalysisFinished(summary) => {
                    let cancel_note = if summary.cancelled {
                        " (paused early)"
                    } else {
                        ""
                    };
                    self.last_summary_text = Some(format!(
                        "Sonic Map: {} analyzed • {} cached • {} tracks plotted{cancel_note}",
                        summary.analyzed, summary.skipped_cached, summary.layout_points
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
                EngineEvent::BatchPlaylistExportFinished(summary) => {
                    let msg = format!(
                        "Exported {} playlist(s): {} track(s) -> {}",
                        summary.playlists_exported,
                        summary.exported_count,
                        summary.dest_parent_dir.display()
                    );
                    self.last_summary_text = Some(msg.clone());
                    self.playlist_state.last_exported_dir = Some(summary.dest_parent_dir);
                    self.playlist_state.status_banner = Some(msg);
                    self.playlist_state.overview_multi_select = false;
                    self.playlist_state.overview_checked_ids.clear();
                    self.playlist_state.overview_last_checked_id = None;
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
                EngineEvent::GenreFolderMerged(summary) => {
                    let note = if self.config.is_in_place_mode() {
                        "in-place catalog updated".to_string()
                    } else if summary.empty_folder_removed {
                        "empty folder removed".to_string()
                    } else {
                        "folder kept (check non-audio files)".to_string()
                    };
                    self.last_summary_text = Some(format!(
                        "Merged {} track(s) \"{}\" -> \"{}\" ({note})",
                        summary.tracks_moved, summary.source_genre, summary.target_genre
                    ));
                    if summary.tracks_failed > 0 {
                        self.last_error = Some(format!(
                            "Merged \"{}\" -> \"{}\" with {} track error(s); check Activity Log.",
                            summary.source_genre, summary.target_genre, summary.tracks_failed
                        ));
                    }
                    need_refresh = true;
                }
                EngineEvent::EmptyGenreFoldersCleaned { removed_count } => {
                    self.last_summary_text = Some(if removed_count > 0 {
                        format!("Removed {removed_count} empty genre folder(s) from MUSIC\\")
                    } else {
                        "No empty genre folders found in MUSIC\\".to_string()
                    });
                    need_refresh = true;
                }
                EngineEvent::AllModelsDownloadFinished {
                    regene_installed,
                    ai_installed,
                    error,
                } => {
                    self.regene_model_installed = regene_installed;
                    self.ai_model_installed = ai_installed;
                    self.onnx_setup_downloading = false;
                    self.onnx_setup_error = error.clone();
                    if regene_installed && ai_installed && error.is_none() {
                        self.config.onnx_setup_prompt_dismissed = true;
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                    }
                    need_refresh = true;
                }
                EngineEvent::UpdateCheckFinished { manual, outcome } => {
                    self.checking_for_updates = false;
                    match outcome {
                        Ok(UpdateCheckOutcome::UpToDate { current_version }) => {
                            if manual {
                                self.update_status_msg =
                                    Some(format!("MuzJetter v{current_version} is up to date."));
                            }
                        }
                        Ok(UpdateCheckOutcome::UpdateAvailable(info)) => {
                            let skipped = !manual
                                && self.config.skipped_update_version.as_deref()
                                    == Some(info.latest_version.as_str());
                            self.update_status_msg =
                                Some(format!("Update available: v{}", info.latest_version));
                            self.update_error_msg = None;
                            if !skipped {
                                self.update_modal_open = true;
                            }
                            self.available_update = Some(info);
                        }
                        Err(err) => {
                            if manual {
                                self.update_status_msg = Some(format!("Update check failed: {err}"));
                            }
                        }
                    }
                }
                EngineEvent::UpdateInstalledRestartRequired { exe_path, .. } => {
                    self.update_installing = false;
                    self.pending_restart_exe = Some(exe_path);
                }
                EngineEvent::UpdateInstallFailed(err) => {
                    self.update_installing = false;
                    self.update_error_msg = Some(err);
                }
                EngineEvent::Error(err) => {
                    self.last_error = Some(err);
                    need_refresh = true;
                }
                EngineEvent::HistoryChanged(snap) => {
                    self.history = snap;
                }
                EngineEvent::HistoryActionFinished {
                    is_redo,
                    label,
                    applied,
                    failed,
                } => {
                    let verb = if is_redo { "Redid" } else { "Undid" };
                    let fail_str = if failed > 0 {
                        format!(" ({failed} failed)")
                    } else {
                        String::new()
                    };
                    self.last_summary_text = Some(format!(
                        "{verb}: {label} ({applied} item(s){fail_str})"
                    ));
                    if !is_redo {
                        if let Some(restored_pid) = self.playlist_state.last_deleted_playlist_id {
                            if let Ok(Some(snap)) = self.db.get_playlist_snapshot(restored_pid) {
                                self.playlist_state.active_playlist_id = Some(restored_pid);
                                self.playlist_state.active_name = snap.name.clone();
                                self.playlist_state.name_edit_buf = snap.name;
                                self.playlist_state.draft_track_ids = snap.track_ids;
                                self.playlist_state.focused_overview_playlist_id =
                                    Some(restored_pid);
                                self.playlist_state.auto_loaded = true;
                                self.playlist_state.last_deleted_playlist_id = None;
                            }
                        }
                    }
                    need_refresh = true;
                }
            }
        }

        if need_refresh {
            self.refresh_catalog_views();
        } else if need_regene_refresh {
            self.refresh_regene_only();
        }
    }

    fn sync_now_playing_track(&mut self) {
        let cur = self.audio.current_track_id();
        if cur != self.now_playing_track_id {
            self.now_playing_track_id = cur;
            self.now_playing_track =
                cur.and_then(|id| self.db.get_track_by_id(id).ok().flatten());
        }
    }

    fn render_now_playing_bottom_panel(&mut self, ctx: &egui::Context) {
        let Some(track_id) = self.audio.current_track_id() else {
            return;
        };

        let track_opt = self.now_playing_track.clone();
        let display_name = match track_opt.as_ref() {
            Some(t) => match (&t.artist, &t.title) {
                (Some(a), Some(title)) if !a.trim().is_empty() && !title.trim().is_empty() => {
                    format!("{} - {}", a.trim(), title.trim())
                }
                (_, Some(title)) if !title.trim().is_empty() => title.trim().to_string(),
                _ => t.file_name.clone(),
            },
            None => self
                .audio
                .current_path()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("Playing Track")
                .to_string(),
        };

        let is_paused = self.audio.is_paused();
        let is_muted = self.audio.is_muted();
        let needle_pct = self.audio.needle_drop_percent();
        let in_current_set = self.playlist_state.draft_track_ids.contains(&track_id);
        let active_set_name = self.playlist_state.active_name.clone();
        let playlists_snapshot = self.playlists.clone();
        let total_secs = self.audio.total_duration().as_secs_f64().max(0.1);
        let mut pos_secs = self.audio.display_position_secs().clamp(0.0, total_secs);
        let reconnecting_dev = self.audio.reconnecting_device_label();
        let mut scrub_preview: Option<f64> = None;
        let mut scrub_commit: Option<f64> = None;

        let mut toggle_pause = false;
        let mut stop_clicked = false;
        let mut toggle_mute = false;
        let mut seek_back_10 = false;
        let mut seek_fwd_10 = false;
        let mut seek_needle = false;
        let mut add_to_set = false;
        let mut add_to_playlist: Option<(i64, String)> = None;
        let mut create_playlist_name: Option<String> = None;
        let mut locate_in_library = false;
        let mut edit_tags = false;
        let mut toggle_autoplay = false;
        let autoplay_on = self.config.continuous_autoplay;

        egui::TopBottomPanel::bottom("now_playing_bottom_panel")
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::none()
                    .fill(palette().bg_primary)
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                let avail_w = ui.available_width();
                let max_title_w = (avail_w * 0.24).clamp(120.0, 280.0);
                let single_w_id = egui::Id::new("now_playing_single_row_w");
                let prev_single_w: Option<f32> = ui.data_mut(|d| d.get_temp(single_w_id));
                let use_single_row = prev_single_w.is_none_or(|w| w <= avail_w - 4.0);

                let card_frame_style = egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, accent_cyan().gamma_multiply(0.65)))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 6.0));

                let mut render_card_contents = |ui: &mut Ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);

                    // 1. Transport controls & high-contrast DJ playhead scrubber
                    let pause_icon = if is_paused {
                        UiIcon::Play
                    } else {
                        UiIcon::Pause
                    };
                    if ui_icon_button(ui, pause_icon, egui::vec2(26.0, 22.0), accent_cyan())
                        .on_hover_text(if is_paused {
                            "Resume playback (Space)"
                        } else {
                            "Pause playback (Space)"
                        })
                        .clicked()
                    {
                        toggle_pause = true;
                    }
                    if ui_icon_button(ui, UiIcon::Stop, egui::vec2(24.0, 22.0), accent_red())
                        .on_hover_text("Stop playback")
                        .clicked()
                    {
                        stop_clicked = true;
                    }
                    let mute_icon = if is_muted {
                        UiIcon::VolumeMuted
                    } else {
                        UiIcon::VolumeOn
                    };
                    let mute_col = if is_muted {
                        accent_amber()
                    } else {
                        text_primary()
                    };
                    if ui_icon_button(ui, mute_icon, egui::vec2(24.0, 22.0), mute_col)
                        .on_hover_text("Toggle mute (M)")
                        .clicked()
                    {
                        toggle_mute = true;
                    }
                    if ui
                        .small_button("-10s")
                        .on_hover_text("Skip back 10 seconds (Left / A)")
                        .clicked()
                    {
                        seek_back_10 = true;
                    }
                    if ui
                        .small_button(format!("{needle_pct}%"))
                        .on_hover_text(format!("Jump to {needle_pct}% needle drop cue"))
                        .clicked()
                    {
                        seek_needle = true;
                    }
                    if ui
                        .small_button("+10s")
                        .on_hover_text("Skip forward 10 seconds (Right / D)")
                        .clicked()
                    {
                        seek_fwd_10 = true;
                    }
                    let auto_btn = if autoplay_on {
                        egui::Button::new(
                            RichText::new("Auto-Next")
                                .size(11.5)
                                .strong()
                                .color(text_on_accent()),
                        )
                        .fill(accent_emerald())
                    } else {
                        egui::Button::new(
                            RichText::new("Auto-Next")
                                .size(11.5)
                                .color(text_muted()),
                        )
                    };
                    if ui
                        .add(auto_btn)
                        .on_hover_text(
                            "Automatically play the next track from 0:00 when this track finishes",
                        )
                        .clicked()
                    {
                        toggle_autoplay = true;
                    }

                    let scrubber_w = (avail_w * 0.22).clamp(170.0, 320.0);
                    ui.label(
                        RichText::new(format_mm_ss(pos_secs))
                            .monospace()
                            .size(12.0)
                            .strong()
                            .color(text_primary()),
                    );
                    let (dragged, committed, _) = render_playhead_scrubber(
                        ui,
                        scrubber_w,
                        22.0,
                        &mut pos_secs,
                        total_secs,
                        Some(needle_pct),
                    );
                    if dragged {
                        scrub_preview = Some(pos_secs);
                    } else if committed {
                        scrub_commit = Some(pos_secs);
                    }
                    ui.label(
                        RichText::new(format_mm_ss(total_secs))
                            .monospace()
                            .size(11.5)
                            .color(text_muted()),
                    );
                    if !is_paused || reconnecting_dev.is_some() {
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    }
                    if let Some(ref dev_name) = reconnecting_dev {
                        status_pill(
                            ui,
                            &format!("⚠ Reconnecting: {dev_name}"),
                            accent_amber(),
                        );
                    }

                    ui.separator();

                    // 2. Track Metadata Summary
                    ui.label(
                        RichText::new("Now Playing:")
                            .size(11.5)
                            .strong()
                            .color(accent_emerald()),
                    );
                    let hover_full = track_opt
                        .as_ref()
                        .map(|t| format!("{display_name}\n{}", t.file_path))
                        .unwrap_or_else(|| display_name.clone());
                    let title_galley = ui.painter().layout_no_wrap(
                        display_name.clone(),
                        egui::FontId::proportional(12.5),
                        text_primary(),
                    );
                    let bounded_w = title_galley.size().x.min(max_title_w).max(20.0);
                    let title_resp = ui.allocate_ui_with_layout(
                        egui::vec2(bounded_w, 18.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&display_name)
                                        .size(12.5)
                                        .strong()
                                        .color(text_primary()),
                                )
                                .truncate(),
                            )
                        },
                    );
                    let _ = title_resp.inner.on_hover_text(hover_full);

                    if let Some(ref t) = track_opt {
                        status_pill(ui, &t.genre, genre_color(&t.genre));
                        if let Some(bpm) = t.bpm.filter(|b| b.is_finite() && *b > 0.0) {
                            let bpm_str = if (bpm - bpm.round()).abs() < 0.05 {
                                format!("{:.0} BPM", bpm.round())
                            } else {
                                format!("{bpm:.1} BPM")
                            };
                            status_pill(ui, &bpm_str, accent_amber());
                        }
                        if let Some(key) = t
                            .musical_key
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            status_pill(ui, key, accent_purple());
                        }
                    }

                    ui.separator();

                    // 3. DJ Quick Actions
                    let set_lbl = if in_current_set {
                        format!("✓ In Set ({active_set_name})")
                    } else {
                        format!("+ Set ({active_set_name})")
                    };
                    let set_col = if in_current_set {
                        accent_emerald()
                    } else {
                        accent_cyan()
                    };
                    if ui
                        .small_button(RichText::new(set_lbl).strong().color(set_col))
                        .on_hover_text("Add playing track to the active Set Builder draft (P)")
                        .clicked()
                    {
                        add_to_set = true;
                    }

                    ui.menu_button(
                        RichText::new("+ Playlist ▾").size(12.0).color(text_primary()),
                        |ui| {
                            if playlists_snapshot.is_empty() {
                                ui.label(
                                    RichText::new("No saved playlists yet")
                                        .size(11.5)
                                        .color(text_muted()),
                                );
                            } else {
                                for pl in &playlists_snapshot {
                                    if ui
                                        .button(format!("{} ({})", pl.name, pl.track_count))
                                        .clicked()
                                    {
                                        add_to_playlist = Some((pl.id, pl.name.clone()));
                                        ui.close_menu();
                                    }
                                }
                            }
                            ui.separator();
                            ui.label(
                                RichText::new("New playlist with this track:")
                                    .size(11.0)
                                    .color(text_muted()),
                            );
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.now_playing_playlist_new_name,
                                    )
                                    .hint_text("Playlist name…")
                                    .desired_width(130.0),
                                );
                                let trimmed = self.now_playing_playlist_new_name.trim().to_string();
                                let enter_create = resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    && !trimmed.is_empty();
                                if (ui.small_button("Create").clicked() || enter_create)
                                    && !trimmed.is_empty()
                                {
                                    create_playlist_name = Some(trimmed);
                                    self.now_playing_playlist_new_name.clear();
                                    ui.close_menu();
                                }
                            });
                        },
                    );

                    if track_opt.is_some() {
                        if ui_icon_button(ui, UiIcon::Search, egui::vec2(24.0, 22.0), text_primary())
                            .on_hover_text("Show playing track in Library")
                            .clicked()
                        {
                            locate_in_library = true;
                        }
                        if ui_icon_button(ui, UiIcon::Tag, egui::vec2(24.0, 22.0), text_primary())
                            .on_hover_text("Edit tags / genre for playing track")
                            .clicked()
                        {
                            edit_tags = true;
                        }
                    }
                };

                if use_single_row {
                    ui.horizontal(|ui| {
                        if let Some(w) = prev_single_w {
                            let pad_left = ((avail_w - w) * 0.5).max(0.0);
                            if pad_left > 0.0 {
                                ui.add_space(pad_left);
                            }
                        }
                        let card_resp = card_frame_style.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                render_card_contents(ui);
                            });
                        });
                        let measured_w = card_resp.response.rect.width();
                        ui.data_mut(|d| d.insert_temp(single_w_id, measured_w));
                        if prev_single_w.is_none_or(|p| (p - measured_w).abs() > 1.0) {
                            ui.ctx().request_repaint();
                        }
                    });
                } else {
                    card_frame_style.show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            render_card_contents(ui);
                        });
                    });
                }
            });

        if let Some(secs) = scrub_preview {
            self.audio.set_scrub_preview(secs);
        }
        if let Some(secs) = scrub_commit {
            self.audio.commit_scrub(secs);
        }
        if toggle_pause {
            self.audio.toggle_pause();
        }
        if stop_clicked {
            self.audio.stop();
        }
        if toggle_mute {
            self.audio.toggle_mute();
        }
        if toggle_autoplay {
            self.config.continuous_autoplay = !self.config.continuous_autoplay;
            self.engine
                .send(EngineCommand::UpdateConfig(self.config.clone()));
        }
        if seek_back_10 {
            self.audio.seek_relative(-10.0);
        }
        if seek_fwd_10 {
            self.audio.seek_relative(10.0);
        }
        if seek_needle {
            self.audio.seek_fraction(needle_pct as f64 / 100.0);
        }

        if add_to_set {
            let (added, _skipped) = self.add_tracks_to_active_set_with_undo(&[track_id]);
            let target_name = &self.playlist_state.active_name;
            let msg = if added > 0 {
                format!("Added \"{display_name}\" -> \"{target_name}\"")
            } else {
                format!("Already in \"{target_name}\": {display_name}")
            };
            self.playlist_state.status_banner = Some(msg.clone());
            self.last_summary_text = Some(msg);
            self.refresh_playlists_only();
        }
        if let Some((pl_id, pl_name)) = add_to_playlist {
            match self.append_tracks_to_existing_playlist_with_undo(pl_id, &pl_name, &[track_id]) {
                Ok((added, _)) => {
                    let msg = if added > 0 {
                        format!("Added \"{display_name}\" -> \"{pl_name}\"")
                    } else {
                        format!("Already in \"{pl_name}\": {display_name}")
                    };
                    self.last_summary_text = Some(msg);
                    self.refresh_playlists_only();
                }
                Err(err) => {
                    self.last_error = Some(format!(
                        "Could not add to playlist \"{pl_name}\": {err}"
                    ));
                }
            }
        }
        if let Some(pl_name) = create_playlist_name {
            match self.create_playlist_with_tracks_and_undo(&pl_name, &[track_id]) {
                Ok(_) => {
                    self.last_summary_text = Some(format!(
                        "Created playlist \"{pl_name}\" with \"{display_name}\""
                    ));
                    self.refresh_playlists_only();
                }
                Err(err) => {
                    self.last_error = Some(format!(
                        "Could not create playlist \"{pl_name}\": {err}"
                    ));
                }
            }
        }
        if locate_in_library {
            if let Some(ref t) = track_opt {
                self.library_state.search = t.file_name.clone();
                self.library_state.filter = TrackFilter::All;
                self.library_state.genre_filters.clear();
                self.library_state.exclude_genre_filters = false;
                self.active_tab = ActiveTab::Library;
                self.refresh_tracks_only();
            }
        }
        if edit_tags {
            if let Some(t) = track_opt {
                let ids = vec![t.id];
                let list = vec![t];
                open_tag_editor(&mut self.now_playing_tag_editor, &list, &ids);
            }
        }
    }

    fn render_top_controls(&mut self, ui: &mut Ui) {
        let mut config_changed = false;
        let is_in_place = self.config.is_in_place_mode();
        let is_rescanning_db = self
            .tasks
            .contains_key(&task_kind_key(TaskKind::RescanningDb));

        full_width_card(ui, |ui| {
            // Row 1: App title + primary controls (auto-stacks cleanly on narrower windows)
            let is_settings_tab = self.active_tab == ActiveTab::Settings;
            let help_is_open = self.help_state.open;
            let summary_opt = self.last_summary_text.clone();
            let output_disk_opt = self.output_disk.clone();
            let watch_disk_opt = self.watch_disk.clone();
            let update_badge_ver = if !self.update_modal_open {
                self.available_update
                    .as_ref()
                    .map(|u| u.latest_version.clone())
            } else {
                None
            };
            let mut update_badge_clicked = false;
            let mut undo_clicked = false;
            let mut redo_clicked = false;
            let mut history_clicked = false;
            let mut settings_clicked = false;
            let mut help_clicked = false;
            let mut help_rect: Option<egui::Rect> = None;

            let top_icon_button = |ui: &mut Ui, selected: bool, icon: &str, inactive_col: Color32| {
                let text = if selected {
                    RichText::new(icon)
                        .size(14.5)
                        .strong()
                        .color(text_on_primary_accent())
                } else {
                    RichText::new(icon).size(14.5).strong().color(inactive_col)
                };
                let btn = egui::Button::new(text)
                    .fill(if selected { accent_cyan() } else { bg_elevated() })
                    .stroke(egui::Stroke::new(
                        if selected { 1.5_f32 } else { 1.0_f32 },
                        if selected { accent_cyan() } else { border_subtle() },
                    ))
                    .rounding(egui::Rounding::same(7.0))
                    .min_size(egui::vec2(30.0, 27.0));
                ui.add(btn)
            };

            let icons_w = 178.0_f32;
            let left_area_w = (ui.available_width() - icons_w).max(160.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(left_area_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        responsive_split_bar(
                            ui,
                            "top_controls_row1",
                            920.0,
                            |ui| {
                    ui.label(
                        RichText::new("MuzJetter")
                            .size(18.0)
                            .strong()
                            .color(accent_cyan()),
                    );

                    ui.separator();

                    let disclaimer_ok =
                        self.config.disclaimer_accepted_version >= CURRENT_DISCLAIMER_VERSION;

                    if is_in_place {
                        let can_scan_lib =
                            disclaimer_ok && self.config.output_dir.is_some() && !is_rescanning_db;
                        let scan_resp = ui.add_enabled_ui(can_scan_lib, |ui| {
                            let scan_lbl = if is_rescanning_db {
                                "↻ Scanning Library…"
                            } else {
                                "↻ Scan Library"
                            };
                            if ui
                                .button(RichText::new(scan_lbl).strong().color(accent_emerald()))
                                .on_hover_text(
                                    "Read-only scan of your DJ library folder (never moves or renames any files)",
                                )
                                .clicked()
                            {
                                self.engine.send(EngineCommand::RescanDatabase);
                            }
                        });
                        self.tour_anchors
                            .record(TourAnchor::ScanAction, scan_resp.response.rect);
                    } else {
                        let can_scan = disclaimer_ok
                            && self.config.watch_dir.is_some()
                            && self.config.output_dir.is_some()
                            && !self.is_scanning;

                        let scan_resp = ui.add_enabled_ui(can_scan, |ui| {
                            if ui
                                .button(RichText::new("▶ Scan Now").strong().color(accent_emerald()))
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
                        self.tour_anchors
                            .record(TourAnchor::ScanAction, scan_resp.response.rect);
                    }

                    let mode_resp = egui::Frame::none()
                        .fill(bg_elevated())
                        .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                        .rounding(egui::Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(2.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let is_music = !is_in_place && !self.config.pack_and_app_mode;
                                let music_btn = egui::Button::new(if is_music {
                                    RichText::new("🎵 Sort Downloads")
                                        .strong()
                                        .color(text_on_primary_accent())
                                } else {
                                    RichText::new("🎵 Sort Downloads").color(text_muted())
                                })
                                .fill(if is_music {
                                    accent_cyan()
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(egui::Stroke::NONE)
                                .rounding(egui::Rounding::same(6.0))
                                .wrap_mode(egui::TextWrapMode::Extend);
                                if ui
                                    .add(music_btn)
                                    .on_hover_text(
                                        "Downloads Organizer (Music): sorts loose tracks & music ZIPs from Watch Folder into genre folders",
                                    )
                                    .clicked()
                                    && !is_music
                                {
                                    self.config.pack_and_app_mode = false;
                                    if is_in_place {
                                        if let Some(pid) = self
                                            .config
                                            .most_recent_profile_with_mode(LibraryMode::Organizer)
                                            .map(|p| p.id.clone())
                                        {
                                            self.switch_to_profile(&pid);
                                        } else {
                                            self.config.library_mode = LibraryMode::Organizer;
                                            config_changed = true;
                                        }
                                    } else {
                                        config_changed = true;
                                    }
                                }

                                let is_packs = !is_in_place && self.config.pack_and_app_mode;
                                let packs_btn = egui::Button::new(if is_packs {
                                    RichText::new("📦 Packs & Apps").strong().color(text_on_accent())
                                } else {
                                    RichText::new("📦 Packs & Apps").color(text_muted())
                                })
                                .fill(if is_packs {
                                    accent_purple()
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(egui::Stroke::NONE)
                                .rounding(egui::Rounding::same(6.0))
                                .wrap_mode(egui::TextWrapMode::Extend);
                                if ui
                                    .add(packs_btn)
                                    .on_hover_text(
                                        "Downloads Organizer (Packs & Apps): extracts app/VST ZIPs to APPS\\ and other ZIPs to SAMPLEPACKS\\",
                                    )
                                    .clicked()
                                    && !is_packs
                                {
                                    self.config.pack_and_app_mode = true;
                                    if is_in_place {
                                        if let Some(pid) = self
                                            .config
                                            .most_recent_profile_with_mode(LibraryMode::Organizer)
                                            .map(|p| p.id.clone())
                                        {
                                            self.switch_to_profile(&pid);
                                        } else {
                                            self.config.library_mode = LibraryMode::Organizer;
                                            config_changed = true;
                                        }
                                    } else {
                                        config_changed = true;
                                    }
                                }

                                let dj_btn = egui::Button::new(if is_in_place {
                                    RichText::new("🎧 DJ Tag-Only").strong().color(text_on_accent())
                                } else {
                                    RichText::new("🎧 DJ Tag-Only").color(text_muted())
                                })
                                .fill(if is_in_place {
                                    accent_emerald()
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(egui::Stroke::NONE)
                                .rounding(egui::Rounding::same(6.0))
                                .wrap_mode(egui::TextWrapMode::Extend);
                                if ui
                                    .add(dj_btn)
                                    .on_hover_text(
                                        "DJ Tag-Only Mode: scan an existing Rekordbox/Serato/Traktor folder and edit genres/tags IN PLACE (never moves files)",
                                    )
                                    .clicked()
                                    && !is_in_place
                                {
                                    self.enter_dj_tag_only_mode();
                                }
                            });
                        });
                    self.tour_anchors
                        .record(TourAnchor::ModeSwitcher, mode_resp.response.rect);

                    if is_in_place {
                        status_pill(ui, "🔒 Files Never Moved", accent_emerald());
                    } else {
                        if self.config.pack_and_app_mode {
                            status_pill(ui, "MP3/WAV ignored", accent_purple());
                        }

                        if ui
                            .checkbox(&mut self.config.dry_run, "Dry Run")
                            .on_hover_text(
                                "Preview what would happen without moving or extracting any files",
                            )
                            .changed()
                        {
                            config_changed = true;
                        }

                        if self.config.copy_instead_of_move {
                            status_pill(ui, "COPY MODE", accent_emerald());
                        }

                        ui.separator();

                        let watch_area = ui.add_enabled_ui(disclaimer_ok, |ui| {
                            let is_watching = self.config.instant_watch_enabled;
                            let watch_btn = egui::Button::new(if is_watching {
                                RichText::new("👁 Auto-Watch: ON")
                                    .strong()
                                    .color(text_on_accent())
                            } else {
                                RichText::new("👁 Auto-Watch: OFF").color(text_muted())
                            })
                            .fill(if is_watching {
                                accent_emerald()
                            } else {
                                bg_elevated()
                            })
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                if is_watching {
                                    accent_emerald()
                                } else {
                                    border_subtle()
                                },
                            ))
                            .rounding(egui::Rounding::same(6.0))
                            .wrap_mode(egui::TextWrapMode::Extend);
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
                                                    self.pending_watch_safety =
                                                        Some(PendingWatchSafety {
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
                        self.tour_anchors
                            .record(TourAnchor::AutoWatch, watch_area.response.rect);
                    }

                    ui.separator();

                    let can_undo = !self.history.undo_stack.is_empty();
                    let undo_tip = self
                        .history
                        .undo_stack
                        .last()
                        .map(|item| format!("Undo: {} (Ctrl+Z)", item.label))
                        .unwrap_or_else(|| "Nothing to undo (Ctrl+Z)".to_string());
                    if ui
                        .add_enabled_ui(can_undo, |ui| {
                            ui_icon_button(ui, UiIcon::Undo, egui::vec2(24.0, 22.0), text_primary())
                        })
                        .inner
                        .on_hover_text(undo_tip)
                        .clicked()
                    {
                        undo_clicked = true;
                    }

                    let can_redo = !self.history.redo_stack.is_empty();
                    let redo_tip = self
                        .history
                        .redo_stack
                        .last()
                        .map(|item| format!("Redo: {} (Ctrl+Y / Ctrl+Shift+Z)", item.label))
                        .unwrap_or_else(|| {
                            "Nothing to redo (Ctrl+Y / Ctrl+Shift+Z)".to_string()
                        });
                    if ui
                        .add_enabled_ui(can_redo, |ui| {
                            ui_icon_button(ui, UiIcon::Redo, egui::vec2(24.0, 22.0), text_primary())
                        })
                        .inner
                        .on_hover_text(redo_tip)
                        .clicked()
                    {
                        redo_clicked = true;
                    }

                    let total_hist =
                        self.history.undo_stack.len() + self.history.redo_stack.len();
                    let hist_lbl = if total_hist > 0 {
                        format!("History ({total_hist}) ▾")
                    } else {
                        "History ▾".to_string()
                    };
                    let hist_btn = egui::Button::new(if self.history_popover_open {
                        RichText::new(&hist_lbl)
                            .size(11.5)
                            .strong()
                            .color(text_on_primary_accent())
                    } else {
                        RichText::new(&hist_lbl).size(11.5).color(text_muted())
                    })
                    .fill(if self.history_popover_open {
                        accent_cyan()
                    } else {
                        bg_elevated()
                    })
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if self.history_popover_open {
                            accent_cyan()
                        } else {
                            border_subtle()
                        },
                    ))
                    .rounding(egui::Rounding::same(6.0))
                    .wrap_mode(egui::TextWrapMode::Extend);
                    if ui
                        .add(hist_btn)
                        .on_hover_text("View Undo / Redo action history & jump to any step")
                        .clicked()
                    {
                        history_clicked = true;
                    }
                },
                |ui| {
                    let mut rendered_disk = false;
                    if let Some(ref d) = output_disk_opt {
                        let lbl = if is_in_place {
                            "Library Drive"
                        } else {
                            "Output Drive"
                        };
                        render_disk_gauge(ui, lbl, d);
                        rendered_disk = true;
                    }
                    if let Some(ref wd) = watch_disk_opt {
                        let same_drive = output_disk_opt
                            .as_ref()
                            .is_some_and(|od| od.mount_point == wd.mount_point);
                        if !same_drive {
                            if rendered_disk {
                                ui.separator();
                            }
                            render_disk_gauge(ui, "Watch Drive", wd);
                            rendered_disk = true;
                        }
                    }
                    if rendered_disk && summary_opt.is_some() {
                        ui.separator();
                    }
                    if let Some(ref txt) = summary_opt {
                        let sum_max_w = ui.available_width().max(60.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(sum_max_w, 20.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(txt).size(12.0).color(text_muted()),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(txt);
                            },
                        );
                    }
                    if let Some(ref ver) = update_badge_ver {
                        let upd_btn = egui::Button::new(
                            RichText::new(format!("⬆ Update v{ver}"))
                                .size(11.5)
                                .strong()
                                .color(text_on_accent()),
                        )
                        .fill(accent_emerald())
                        .rounding(egui::Rounding::same(12.0))
                        .wrap_mode(egui::TextWrapMode::Extend);
                        if ui
                            .add(upd_btn)
                            .on_hover_text("A new MuzJetter release is ready to install")
                            .clicked()
                        {
                            update_badge_clicked = true;
                        }
                    }
                },
            );
                    },
                );

                let cur_audio_vol = self.config.audio_volume;
                let cur_audio_muted = self.audio.is_muted();
                let mut vol_outcome = None;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let settings_tip = if is_settings_tab {
                        "Close Settings and return to previous tab"
                    } else {
                        "Open Settings (Watch behavior, audio output, genres, libraries)"
                    };
                    if top_icon_button(ui, is_settings_tab, "⚙", text_primary())
                        .on_hover_text(settings_tip)
                        .clicked()
                    {
                        settings_clicked = true;
                    }
                    let h_resp = top_icon_button(ui, help_is_open, "?", accent_cyan())
                        .on_hover_text(
                            "Open Context-Aware Help, Guided Tours & PDF Manual (F1)",
                        );
                    if h_resp.clicked() {
                        help_clicked = true;
                    }
                    help_rect = Some(h_resp.rect);
                    ui.add_space(4.0);
                    vol_outcome = Some(render_volume_knob(ui, cur_audio_vol, cur_audio_muted));
                });
                if let Some(v) = vol_outcome {
                    if v.toggle_mute {
                        self.audio.toggle_mute();
                    }
                    if v.volume_changed {
                        self.config.audio_volume = v.volume;
                        self.audio.set_volume(v.volume);
                    }
                    if v.drag_committed {
                        config_changed = true;
                    }
                }
            });

            if let Some(rect) = help_rect {
                self.tour_anchors.record(TourAnchor::HelpButton, rect);
            }
            if update_badge_clicked {
                self.update_modal_open = true;
            }
            if undo_clicked {
                self.trigger_undo_steps(1);
            }
            if redo_clicked {
                self.trigger_redo_steps(1);
            }
            if history_clicked {
                self.history_popover_open = !self.history_popover_open;
            }
            if help_clicked {
                self.help_state.open = !self.help_state.open;
            }
            if settings_clicked {
                if self.active_tab == ActiveTab::Settings {
                    self.active_tab = resolve_settings_return_tab(
                        self.previous_tab_before_settings,
                        self.config.is_in_place_mode(),
                    );
                } else {
                    self.previous_tab_before_settings = self.active_tab;
                    self.active_tab = ActiveTab::Settings;
                }
            }

            ui.add_space(6.0);

            // Row 2: Folder Pickers + Quick Library Switcher
            let folder_row_resp = ui.vertical(|ui| {
            if is_in_place {
                let avail_w = ui.available_width();
                let max_path_w = (avail_w - 300.0).clamp(140.0, 520.0);
                ui.add_enabled_ui(!is_rescanning_db, |ui| {
                    let mut picked_lib = self.config.output_dir.clone();
                    if folder_picker_row(
                        ui,
                        "DJ Library Folder (In-Place):",
                        &mut picked_lib,
                        max_path_w,
                    ) {
                        if let Some(new_dir) = picked_lib {
                            let is_same = self
                                .config
                                .output_dir
                                .as_deref()
                                .is_some_and(|cur| normalize_db_path(cur) == normalize_db_path(&new_dir));
                            if !is_same {
                                self.switch_to_library_for_output_with_mode(
                                    &new_dir,
                                    LibraryMode::InPlaceTagger,
                                    false,
                                    true,
                                );
                            }
                        }
                    }
                });
                if self.config.library_profiles.len() >= 2 {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Active Library:").size(11.5).color(text_muted()));
                        let active_name = self
                            .config
                            .library_profiles
                            .iter()
                            .find(|p| p.id == self.config.active_library_id)
                            .map(|p| p.name.clone())
                            .unwrap_or_else(|| "Default Library".to_string());
                        let mut switch_target: Option<String> = None;
                        egui::ComboBox::from_id_salt("quick_library_switcher_inplace")
                            .selected_text(format!("🎧 {active_name} [Tag-Only]"))
                            .width(260.0)
                            .show_ui(ui, |ui| {
                                for p in &self.config.library_profiles {
                                    let selected = p.id == self.config.active_library_id;
                                    if ui
                                        .selectable_label(
                                            selected,
                                            format!(
                                                "{} [{}]  ({})",
                                                p.name,
                                                p.mode.label(),
                                                p.output_dir.display()
                                            ),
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
            } else {
                let avail_w = ui.available_width();
                let side_by_side = avail_w >= 860.0;
                let max_path_w = if side_by_side {
                    (avail_w * 0.24).clamp(120.0, 300.0)
                } else {
                    (avail_w - 280.0).clamp(120.0, 420.0)
                };

                let mut new_watch_picked: Option<PathBuf> = None;
                let mut new_output_picked: Option<PathBuf> = None;
                let mut switch_profile_id: Option<String> = None;

                let mut render_watch_group = |ui: &mut Ui| {
                    let mut picked_watch = self.config.watch_dir.clone();
                    if folder_picker_row(
                        ui,
                        "Watch Folder (Downloads):",
                        &mut picked_watch,
                        max_path_w,
                    ) {
                        new_watch_picked = picked_watch;
                    }
                };

                let mut render_output_group = |ui: &mut Ui| {
                    ui.add_enabled_ui(!self.is_scanning, |ui| {
                        let mut picked_output = self.config.output_dir.clone();
                        if folder_picker_row(
                            ui,
                            "Output Folder (Sorted Library):",
                            &mut picked_output,
                            max_path_w,
                        ) {
                            new_output_picked = picked_output;
                        }

                        if self.config.library_profiles.len() >= 2 {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Active Library:")
                                        .size(11.5)
                                        .color(text_muted()),
                                );
                                let active_name = self
                                    .config
                                    .library_profiles
                                    .iter()
                                    .find(|p| p.id == self.config.active_library_id)
                                    .map(|p| p.name.clone())
                                    .unwrap_or_else(|| "Default Library".to_string());
                                egui::ComboBox::from_id_salt("quick_library_switcher")
                                    .selected_text(format!("📚 {active_name}"))
                                    .width(220.0)
                                    .show_ui(ui, |ui| {
                                        for p in &self.config.library_profiles {
                                            let selected = p.id == self.config.active_library_id;
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    format!(
                                                        "{} [{}]  ({})",
                                                        p.name,
                                                        p.mode.label(),
                                                        p.output_dir.display()
                                                    ),
                                                )
                                                .clicked()
                                                && !selected
                                            {
                                                switch_profile_id = Some(p.id.clone());
                                            }
                                        }
                                    });
                            });
                        }
                    });
                };

                if side_by_side {
                    ui.horizontal_top(|ui| {
                        render_watch_group(ui);
                        ui.add_space(18.0);
                        ui.vertical(|ui| {
                            render_output_group(ui);
                        });
                    });
                } else {
                    render_watch_group(ui);
                    ui.add_space(4.0);
                    render_output_group(ui);
                }

                if let Some(new_watch) = new_watch_picked {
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

                if let Some(new_out) = new_output_picked {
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
                                            let cnt =
                                                CatalogDb::quick_track_count_for_db_file(&db_p);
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

                if let Some(pid) = switch_profile_id {
                    self.switch_to_profile(&pid);
                }
            }
            });
            self.tour_anchors
                .record(TourAnchor::FolderPickers, folder_row_resp.response.rect);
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

        let is_muted = self.audio.is_muted();
        let pending_count = self.pending_zips.len();
        let ambiguous_count = self.ambiguous_zips.len();
        let has_right_alerts = is_muted || pending_count > 0 || ambiguous_count > 0;

        let has_telemetry = show_new_files
            || has_right_alerts
            || self.low_disk_pause_msg.is_some()
            || self.last_error.is_some();

        if !has_telemetry {
            return;
        }

        ui.add_space(4.0);
        full_width_card(ui, |ui| {
            let mut open_zip_tab = false;
            let mut toggle_mute = false;

            let render_left = |ui: &mut Ui| {
                // Pulsing New Files Detected badge
                if show_new_files {
                    let t = ui.input(|i| i.time);
                    let pulse = ((t * 4.0).sin() * 0.5 + 0.5) as f32;
                    let dot_alpha = (120.0 + pulse * 135.0) as u8;
                    let em = accent_emerald();
                    let dot_color = Color32::from_rgba_unmultiplied(em.r(), em.g(), em.b(), dot_alpha);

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
                                    accent_emerald()
                                } else {
                                    accent_amber()
                                }),
                        );
                        if !self.waiting_download_names.is_empty() {
                            resp.on_hover_text(self.waiting_download_names.join("\n"));
                        }
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(90));
                }
            };

            if show_new_files && has_right_alerts {
                responsive_split_bar(ui, "telemetry_strip", 760.0, render_left, |ui| {
                    let (tm, oz) =
                        render_telemetry_alert_buttons(ui, is_muted, ambiguous_count, pending_count);
                    toggle_mute |= tm;
                    open_zip_tab |= oz;
                });
            } else if show_new_files {
                toolbar_wrapped(ui, render_left);
            } else if has_right_alerts {
                toolbar_wrapped(ui, |ui| {
                    let (tm, oz) =
                        render_telemetry_alert_buttons(ui, is_muted, ambiguous_count, pending_count);
                    toggle_mute |= tm;
                    open_zip_tab |= oz;
                });
            }

            if toggle_mute {
                self.audio.toggle_mute();
            }
            if open_zip_tab {
                self.active_tab = ActiveTab::ZipCleanup;
            }

            if let Some(ref warn_msg) = self.low_disk_pause_msg {
                ui.add_space(4.0);
                ui.label(RichText::new(warn_msg).strong().color(accent_red()));
            }

            if let Some(ref err) = self.last_error.clone() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Error: {err}")).color(accent_red()));
                    if ui.small_button("Dismiss").clicked() {
                        self.last_error = None;
                    }
                });
            }
        });
    }

    fn render_nav_tabs(&mut self, ui: &mut Ui) {
        if self.config.is_in_place_mode() && self.active_tab == ActiveTab::ZipCleanup {
            self.active_tab = ActiveTab::Library;
        }
        let in_place = self.config.is_in_place_mode();
        let lib_tip = if self.stats.total_tracks > 0 {
            format!("Library - {} track(s) (Key 2)", self.stats.total_tracks)
        } else {
            "Library (Key 2)".to_string()
        };
        let sonic_tip = if self.sonic_map_coverage.0 > 0 {
            format!("Sonic Sound Map - {} mapped (Key 3)", self.sonic_map_coverage.0)
        } else {
            "Sonic Sound Map (Key 3)".to_string()
        };
        let zip_badge_count = self.pending_zips.len() + self.ambiguous_zips.len();
        let zip_tip = if zip_badge_count > 0 {
            format!("ZIP Cleanup - {zip_badge_count} pending (Key 4)")
        } else {
            "ZIP Cleanup (Key 4)".to_string()
        };
        let regene_pending = self.regene_counts.pending;
        let regene_tip = if regene_pending > 0 {
            format!("Re-genre Lab - {regene_pending} pending (Key 5)")
        } else {
            "Re-genre Lab (Key 5)".to_string()
        };
        let ai_likely = self.ai_counts.likely_ai;
        let ai_tip = if ai_likely > 0 {
            format!("AI Detector - {ai_likely} likely AI (Key 6)")
        } else {
            "AI Detector (Key 6)".to_string()
        };

        let mut next_tab = self.active_tab;
        let center_nav_tabs = self.config.center_nav_tabs;
        let has_inline_tasks = !self.tasks.is_empty() || self.is_scanning;
        let render_buttons = |ui: &mut Ui, tab: &mut ActiveTab| {
            if primary_nav_tab_icon_button(
                ui,
                NavTabIcon::Home,
                *tab == ActiveTab::Dashboard,
                None,
                "Dashboard (Key 1)",
            )
            .clicked()
            {
                *tab = ActiveTab::Dashboard;
            }
            if primary_nav_tab_icon_button(
                ui,
                NavTabIcon::LibraryNote,
                *tab == ActiveTab::Library,
                None,
                &lib_tip,
            )
            .clicked()
            {
                *tab = ActiveTab::Library;
            }
            if primary_nav_tab_icon_button(
                ui,
                NavTabIcon::SonicPlanet,
                *tab == ActiveTab::SonicMap,
                None,
                &sonic_tip,
            )
            .clicked()
            {
                *tab = ActiveTab::SonicMap;
            }
            if !in_place
                && primary_nav_tab_icon_button(
                    ui,
                    NavTabIcon::ZipArchive,
                    *tab == ActiveTab::ZipCleanup,
                    (zip_badge_count > 0).then_some(zip_badge_count),
                    &zip_tip,
                )
                .clicked()
            {
                *tab = ActiveTab::ZipCleanup;
            }
            if primary_nav_tab_icon_button(
                ui,
                NavTabIcon::ReGenreCycle,
                *tab == ActiveTab::ReGenre,
                (regene_pending > 0).then_some(regene_pending),
                &regene_tip,
            )
            .clicked()
            {
                *tab = ActiveTab::ReGenre;
            }
            if primary_nav_tab_icon_button(
                ui,
                NavTabIcon::AiRobot,
                *tab == ActiveTab::AiDetector,
                (ai_likely > 0).then_some(ai_likely),
                &ai_tip,
            )
            .clicked()
            {
                *tab = ActiveTab::AiDetector;
            }
        };

        ui.add_space(6.0);
        let nav_resp = egui::Frame::none()
            .fill(bg_surface())
            .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
            .rounding(egui::Rounding::same(8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(0.0));
                ui.set_min_height(INLINE_TASK_STRIP_HEIGHT);
                ui.spacing_mut().item_spacing = egui::vec2(11.0, 6.0);

                let avail_w = ui.available_width();
                let nav_w_id = egui::Id::new("nav_tabs_single_row_w");
                let prev_w: Option<f32> = ui.data_mut(|d| d.get_temp(nav_w_id));

                if has_inline_tasks {
                    // Single horizontal row: 6 tab icons + side-by-side task progress bars on the right
                    ui.horizontal(|ui| {
                        ui.set_min_height(INLINE_TASK_STRIP_HEIGHT);
                        ui.set_max_height(INLINE_TASK_STRIP_HEIGHT);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);

                        let est_nav_w = prev_w.unwrap_or(if in_place { 274.0 } else { 331.0 });
                        if center_nav_tabs {
                            let desired_tasks_w = if self.tasks.is_empty() {
                                180.0_f32
                            } else {
                                ((self.tasks.len() as f32) * 190.0 + 36.0).min(avail_w * 0.56)
                            };
                            let centered_pad = ((avail_w - est_nav_w) * 0.5).max(0.0);
                            let max_pad_for_tasks =
                                (avail_w - est_nav_w - desired_tasks_w - 16.0).max(0.0);
                            let pad_left = centered_pad.min(max_pad_for_tasks);
                            if pad_left > 0.0 {
                                ui.add_space(pad_left);
                            }
                        }

                        let inner = ui.horizontal(|ui| render_buttons(ui, &mut next_tab)).response;
                        let measured_w = inner.rect.width();
                        ui.data_mut(|d| d.insert_temp(nav_w_id, measured_w));

                        if ui.available_width() >= 96.0 {
                            ui.add_space(4.0);
                            ui.separator();
                            render_inline_tasks_strip(ui, &self.tasks, self.is_scanning, &self.engine);
                        }
                    });
                } else if center_nav_tabs {
                    let single_row = prev_w.is_none_or(|w| w <= avail_w - 2.0);
                    if single_row {
                        ui.horizontal(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            if let Some(w) = prev_w {
                                let pad_left = ((avail_w - w) * 0.5).max(0.0);
                                if pad_left > 0.0 {
                                    ui.add_space(pad_left);
                                }
                            }
                            let inner = ui.horizontal(|ui| render_buttons(ui, &mut next_tab)).response;
                            let measured_w = inner.rect.width();
                            ui.data_mut(|d| d.insert_temp(nav_w_id, measured_w));
                            if prev_w.is_none_or(|p| (p - measured_w).abs() > 1.0) {
                                ui.ctx().request_repaint();
                            }
                        });
                    } else {
                        toolbar_wrapped(ui, |ui| render_buttons(ui, &mut next_tab));
                    }
                } else {
                    toolbar_wrapped(ui, |ui| render_buttons(ui, &mut next_tab));
                }
            });
        self.active_tab = next_tab;
        self.tour_anchors
            .record(TourAnchor::NavTabs, nav_resp.response.rect);
        ui.add_space(8.0);
    }

    fn render_onnx_setup_modal(&mut self, ctx: &egui::Context) {
        if !self.onnx_setup_modal_open {
            return;
        }

        let both_ready = self.regene_model_installed && self.ai_model_installed;
        let models_dir = AppConfig::data_dir().join("models");
        let active_dl_task = self
            .tasks
            .get(&task_kind_key(TaskKind::DownloadingModel))
            .or_else(|| self.tasks.get(&task_kind_key(TaskKind::DownloadingAiModel)))
            .cloned();

        egui::Window::new("🌐 One-Time Setup: Offline AI Analysis Models")
            .collapsible(false)
            .resizable(false)
            .fixed_size([580.0, 0.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "MuzJetter uses two local ONNX neural models for audio genre classification and AI-generated track detection:",
                    )
                    .size(13.0)
                    .color(text_primary()),
                );
                ui.add_space(6.0);

                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("• Discogs-EffNet400 Genre Classifier (~18 MB)")
                                    .strong()
                                    .color(text_primary()),
                            );
                            status_pill(
                                ui,
                                if self.regene_model_installed {
                                    "✓ Installed"
                                } else {
                                    "Needs Download"
                                },
                                if self.regene_model_installed {
                                    accent_emerald()
                                } else {
                                    accent_amber()
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("• Fakeprint AI-Music Detector (~15 KB)")
                                    .strong()
                                    .color(text_primary()),
                            );
                            status_pill(
                                ui,
                                if self.ai_model_installed {
                                    "✓ Installed"
                                } else {
                                    "Needs Download"
                                },
                                if self.ai_model_installed {
                                    accent_emerald()
                                } else {
                                    accent_amber()
                                },
                            );
                        });
                    });

                ui.add_space(6.0);

                // Firewall Notice Card
                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, accent_amber()))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("🛡 Firewall Notice (One-Time Network Action)")
                                .strong()
                                .size(13.0)
                                .color(accent_amber()),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(
                                "When you click Download below, MuzJetter needs brief internet access to download these two ONNX files from Essentia / Hugging Face. If Windows Defender Firewall or a third-party firewall prompts you, please allow muzjetter.exe for this one-time download.",
                            )
                            .size(12.2)
                            .color(text_primary()),
                        );
                    });

                ui.add_space(6.0);

                // 100% Offline Guarantee Card
                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, accent_emerald()))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("🔒 Runs 100% Offline Forever Afterward")
                                .strong()
                                .size(13.0)
                                .color(accent_emerald()),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(format!(
                                "Once downloaded, both ONNX models are stored locally at {} and execute completely offline on your PC. Your music files are never uploaded anywhere, and the app can be used completely offline from then on.",
                                models_dir.display()
                            ))
                            .size(12.2)
                            .color(text_primary()),
                        );
                    });

                if self.onnx_setup_downloading {
                    ui.add_space(8.0);
                    if let Some(task) = active_dl_task {
                        ui.label(
                            RichText::new(format!("{}: {}", task.kind.label(), task.current_item))
                                .size(12.0)
                                .color(accent_cyan()),
                        );
                        if task.total > 0 {
                            let frac = task.fraction();
                            ui.add(
                                ProgressBar::new(frac)
                                    .text(format!("{:.0}% - {}", frac * 100.0, task.detail))
                                    .desired_height(15.0),
                            );
                        } else {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(&task.detail).size(12.0).color(text_muted()));
                            });
                        }
                    } else {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("Starting ONNX model download…")
                                    .size(12.0)
                                    .color(accent_cyan()),
                            );
                        });
                    }
                }

                if let Some(ref err_msg) = self.onnx_setup_error {
                    ui.add_space(6.0);
                    egui::Frame::none()
                        .fill(tint_surface(accent_red(), 0.16))
                        .stroke(egui::Stroke::new(1.0_f32, accent_red()))
                        .rounding(egui::Rounding::same(6.0))
                        .inner_margin(egui::Margin::same(8.0))
                        .show(ui, |ui| {
                            ui.label(RichText::new(err_msg).size(12.0).color(accent_red()));
                        });
                }

                ui.add_space(10.0);
                toolbar_wrapped(ui, |ui| {
                    if both_ready {
                        if ui
                            .button(
                                RichText::new("✓ Continue")
                                    .strong()
                                    .color(text_on_accent()),
                            )
                            .clicked()
                        {
                            self.config.onnx_setup_prompt_dismissed = true;
                            self.onnx_setup_modal_open = false;
                            self.onnx_setup_error = None;
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                    } else if self.onnx_setup_downloading {
                        if ui.button("Continue in Background").clicked() {
                            self.config.onnx_setup_prompt_dismissed = true;
                            self.onnx_setup_modal_open = false;
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                        if ui
                            .button(RichText::new("Cancel").color(accent_red()))
                            .clicked()
                        {
                            self.engine.send(EngineCommand::CancelCurrentPass);
                        }
                    } else {
                        let dl_lbl = if self.onnx_setup_error.is_some() {
                            "↻ Retry Download (~18 MB)"
                        } else {
                            "⬇ Download Both Models Now (~18 MB)"
                        };
                        if ui
                            .button(RichText::new(dl_lbl).strong().color(accent_emerald()))
                            .clicked()
                        {
                            self.onnx_setup_error = None;
                            self.onnx_setup_downloading = true;
                            self.engine.send(EngineCommand::DownloadAllModels);
                        }
                        if ui
                            .button("Skip for Now")
                            .on_hover_text(
                                "You can still organize files offline now and download the ONNX models later from Re-genre Lab, AI Detector, or Settings.",
                            )
                            .clicked()
                        {
                            self.config.onnx_setup_prompt_dismissed = true;
                            self.onnx_setup_modal_open = false;
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                    }
                });
            });
    }

    fn render_update_modal(&mut self, ctx: &egui::Context) {
        if !self.update_modal_open {
            return;
        }
        let Some(info) = self.available_update.clone() else {
            return;
        };

        let active_dl_task = self
            .tasks
            .get(&task_kind_key(TaskKind::DownloadingUpdate))
            .cloned();

        egui::Window::new(format!("🚀 MuzJetter Update Available ({})", info.tag_name))
            .collapsible(false)
            .resizable(false)
            .fixed_size([560.0, 0.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    status_pill(
                        ui,
                        &format!("Current: v{}", info.current_version),
                        text_muted(),
                    );
                    ui.label(RichText::new("->").strong().color(text_muted()));
                    status_pill(ui, &format!("Latest: v{}", info.latest_version), accent_emerald());
                    if info.exe_size_bytes > 0 {
                        status_pill(ui, &format_bytes(info.exe_size_bytes), accent_cyan());
                    }
                    if info.sha256sums_url.is_some() {
                        status_pill(ui, "SHA-256 Verified", accent_cyan());
                    }
                });

                ui.add_space(6.0);
                ui.label(
                    RichText::new("Release Notes:")
                        .size(12.5)
                        .strong()
                        .color(text_muted()),
                );
                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("update_release_notes_scroll")
                            .max_height(180.0)
                            .show(ui, |ui| {
                                let notes = if info.release_notes.is_empty() {
                                    "See GitHub Releases for full changelog details."
                                } else {
                                    &info.release_notes
                                };
                                ui.label(RichText::new(notes).size(12.0).color(text_primary()));
                            });
                    });

                if self.update_installing {
                    ui.add_space(8.0);
                    if let Some(task) = active_dl_task {
                        if task.total > 0 {
                            let frac = task.fraction();
                            ui.add(
                                ProgressBar::new(frac)
                                    .text(format!("{:.0}% - {}", frac * 100.0, task.detail))
                                    .desired_height(15.0),
                            );
                        } else {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(&task.detail).size(12.0).color(text_muted()));
                            });
                        }
                    } else {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("Downloading and verifying SHA-256 checksum…")
                                    .size(12.0)
                                    .color(accent_cyan()),
                            );
                        });
                    }
                }

                if let Some(ref err_msg) = self.update_error_msg {
                    ui.add_space(6.0);
                    egui::Frame::none()
                        .fill(tint_surface(accent_red(), 0.16))
                        .stroke(egui::Stroke::new(1.0_f32, accent_red()))
                        .rounding(egui::Rounding::same(6.0))
                        .inner_margin(egui::Margin::same(8.0))
                        .show(ui, |ui| {
                            ui.label(RichText::new(err_msg).size(12.0).color(accent_red()));
                        });
                }

                ui.add_space(10.0);
                toolbar_wrapped(ui, |ui| {
                    ui.add_enabled_ui(!self.update_installing, |ui| {
                        if ui
                            .button(
                                RichText::new("⬇ Download & Install Update (Restarts App)")
                                    .strong()
                                    .color(accent_emerald()),
                            )
                            .clicked()
                        {
                            self.update_error_msg = None;
                            self.update_installing = true;
                            self.engine.send(EngineCommand::InstallUpdate(info.clone()));
                        }
                    });
                    if self.update_installing
                        && ui
                            .button(RichText::new("Cancel").color(accent_red()))
                            .clicked()
                    {
                        self.engine.send(EngineCommand::CancelCurrentPass);
                    }
                    ui.add_enabled_ui(!self.update_installing, |ui| {
                        if ui.button("Later").clicked() {
                            self.update_modal_open = false;
                        }
                        if ui.button("Skip This Version").clicked() {
                            self.config.skipped_update_version = Some(info.latest_version.clone());
                            self.update_modal_open = false;
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                    });
                    if ui.button("🌐 View on GitHub").clicked() {
                        open_uri_or_path(&info.release_url);
                    }
                });
            });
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
                        .color(accent_amber()),
                );
                ui.add_space(6.0);

                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("• Downloads Organizer Mode (default): sorts incoming downloads from your Watch Folder into <Output>\\MUSIC\\<Genre>\\. Pointing Organizer Mode at an existing DJ library will relocate files.")
                                .size(12.5)
                                .color(text_primary()),
                        );
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("• DJ Tag-Only Mode (🎧): designed for existing Rekordbox / Serato / Traktor folders. Scans read-only and updates Genre / ID3 tags IN PLACE without ever moving or renaming files.")
                                .size(12.5)
                                .color(accent_emerald()),
                        );
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("• Need non-destructive downloads sorting too? Enable Copy Mode below or use Dry Run to preview safely first.")
                                .size(12.5)
                                .color(text_muted()),
                        );
                    });

                ui.add_space(8.0);
                ui.checkbox(
                    &mut self.disclaimer_start_copy_mode,
                    "Enable Copy Mode in Organizer (non-destructive: copy loose tracks instead of moving originals)",
                );
                ui.checkbox(
                    &mut self.disclaimer_start_tour,
                    "Start 60-second interactive guided tour after continuing (highlights controls live)",
                );
                ui.checkbox(
                    &mut self.disclaimer_checked,
                    "I understand how Move Mode vs DJ Tag-Only Mode works, and I use this app at my own risk.",
                );

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(self.disclaimer_checked, |ui| {
                        if ui
                            .button(
                                RichText::new("I Understand - Accept & Continue")
                                    .strong()
                                    .color(accent_cyan()),
                            )
                            .clicked()
                        {
                            self.config.disclaimer_accepted_version = CURRENT_DISCLAIMER_VERSION;
                            self.config.copy_instead_of_move = self.disclaimer_start_copy_mode;
                            self.force_show_disclaimer = false;
                            if self.disclaimer_start_tour {
                                self.help_state.active_tour = Some(ActiveTour {
                                    track: TourTrack::DownloadsOrganizer,
                                    step: 0,
                                });
                            }
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                        if ui
                            .button(
                                RichText::new("🎧 Start in DJ Tag-Only Mode (Never Moves Files)")
                                    .strong()
                                    .color(accent_emerald()),
                            )
                            .clicked()
                        {
                            self.config.disclaimer_accepted_version = CURRENT_DISCLAIMER_VERSION;
                            self.force_show_disclaimer = false;
                            self.enter_dj_tag_only_mode();
                            if self.disclaimer_start_tour {
                                self.help_state.active_tour = Some(ActiveTour {
                                    track: TourTrack::DjTagOnly,
                                    step: 0,
                                });
                            }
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
        let title_col = if is_high { accent_red() } else { accent_amber() };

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
                    .color(accent_cyan()),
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
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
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
                                    RiskLevel::High => ("HIGH RISK", accent_red()),
                                    RiskLevel::Caution => ("CAUTION", accent_amber()),
                                    RiskLevel::Safe => ("INFO", accent_cyan()),
                                };
                                status_pill(ui, sev_lbl, sev_col);
                                ui.label(
                                    RichText::new(format!("{}: {}", f.category, f.detail))
                                        .size(12.0)
                                        .color(text_primary()),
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
                            RichText::new("🎧 Open in DJ Tag-Only Mode (Recommended - Never Moves Files)")
                                .strong()
                                .color(accent_emerald()),
                        )
                        .clicked()
                    {
                        self.switch_to_library_for_output_with_mode(
                            &pending.target_watch_dir,
                            LibraryMode::InPlaceTagger,
                            false,
                            true,
                        );
                        self.active_tab = ActiveTab::Library;
                        keep_open = false;
                    }

                    if ui
                        .button(RichText::new("Cancel & Pick Another Folder").color(text_primary()))
                        .clicked()
                    {
                        keep_open = false;
                    }

                    if ui
                        .button(
                            RichText::new("Use Copy Mode (Keep Originals Safe)")
                                .strong()
                                .color(accent_cyan()),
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
                        .button(RichText::new("Switch to Dry Run Preview").color(accent_amber()))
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
                            .button(RichText::new("Proceed in Move Mode Anyway").color(accent_red()))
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
        self.switch_to_library_for_output_with_mode(
            output_dir,
            LibraryMode::Organizer,
            reset_db,
            rescan_after,
        );
    }

    fn switch_to_library_for_output_with_mode(
        &mut self,
        output_dir: &Path,
        mode: LibraryMode,
        reset_db: bool,
        rescan_after: bool,
    ) {
        self.audio.stop();
        self.clear_view_selections();
        self.duplicate_report = None;
        self.library_state.dupe_auto_scanned = false;
        let profile = self
            .config
            .activate_profile_for_output_dir_with_mode(output_dir, mode);
        let db_path = AppConfig::db_path_for_profile(&profile);
        self.last_summary_text = Some(format!("Library: {} ({})", profile.name, profile.mode.label()));
        if mode.is_in_place() && self.active_tab == ActiveTab::ZipCleanup {
            self.active_tab = ActiveTab::Library;
        }
        self.engine.send(EngineCommand::SwitchLibrary {
            new_config: self.config.clone(),
            db_path,
            reset_db,
            rescan_after,
        });
    }

    fn enter_dj_tag_only_mode(&mut self) {
        if let Some(pid) = self
            .config
            .most_recent_profile_with_mode(LibraryMode::InPlaceTagger)
            .map(|p| p.id.clone())
        {
            self.switch_to_profile(&pid);
            self.active_tab = ActiveTab::Library;
            return;
        }

        if let Some(picked) = rfd::FileDialog::new()
            .set_title("Select DJ Music Library Folder (Tag-Only - Files Never Moved)")
            .pick_folder()
        {
            self.switch_to_library_for_output_with_mode(
                &picked,
                LibraryMode::InPlaceTagger,
                false,
                true,
            );
            self.active_tab = ActiveTab::Library;
        } else {
            self.config.library_mode = LibraryMode::InPlaceTagger;
            self.engine
                .send(EngineCommand::UpdateConfig(self.config.clone()));
            if self.active_tab == ActiveTab::ZipCleanup {
                self.active_tab = ActiveTab::Dashboard;
            }
        }
    }

    fn switch_to_profile(&mut self, profile_id: &str) {
        self.audio.stop();
        self.clear_view_selections();
        self.duplicate_report = None;
        self.library_state.dupe_auto_scanned = false;
        let Some(profile) = self.config.activate_profile_by_id(profile_id) else {
            return;
        };
        let db_path = AppConfig::db_path_for_profile(&profile);
        self.last_summary_text = Some(format!("Library: {} ({})", profile.name, profile.mode.label()));
        if profile.mode.is_in_place() && self.active_tab == ActiveTab::ZipCleanup {
            self.active_tab = ActiveTab::Library;
        }
        self.engine.send(EngineCommand::SwitchLibrary {
            new_config: self.config.clone(),
            db_path,
            reset_db: false,
            rescan_after: true,
        });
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
                    .color(accent_cyan()),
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
                        .color(text_primary()),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(
                                RichText::new("📂 Load Saved Library for This Folder (Recommended)")
                                    .strong()
                                    .color(accent_emerald()),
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
                                    .color(accent_cyan()),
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
                                    .color(accent_amber()),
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
                        .color(text_primary()),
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
                                    .color(accent_emerald()),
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
                                    .color(accent_cyan()),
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
        restore_ctrl_wheel_zoom_flag(ctx);
        let wanted_accent = (
            self.config.button_accent_preset,
            self.config.custom_button_accent_rgb,
        );
        if self.applied_theme != Some(self.config.theme)
            || self.applied_button_accent != Some(wanted_accent)
        {
            apply_theme(
                ctx,
                self.config.theme,
                self.config.button_accent_preset,
                self.config.custom_button_accent_rgb,
            );
            self.applied_theme = Some(self.config.theme);
            self.applied_button_accent = Some(wanted_accent);
            self.applied_show_tooltips = None;
        }
        if self.applied_show_tooltips != Some(self.config.show_tooltips)
            || self.applied_list_text_size != Some(self.config.list_text_size)
        {
            apply_ui_preferences(ctx, self.config.show_tooltips, self.config.list_text_size);
            self.applied_show_tooltips = Some(self.config.show_tooltips);
            self.applied_list_text_size = Some(self.config.list_text_size);
        }
        if self.applied_needle_drop_percent != Some(self.config.needle_drop_percent) {
            self.audio
                .set_needle_drop_percent(self.config.needle_drop_percent);
            self.applied_needle_drop_percent = Some(self.config.needle_drop_percent);
        }

        self.tour_anchors.clear();

        let disclaimer_open = self.config.disclaimer_accepted_version < CURRENT_DISCLAIMER_VERSION
            || self.force_show_disclaimer;

        if !self.onnx_setup_modal_open
            && !disclaimer_open
            && !self.update_modal_open
            && ctx.input(|i| i.key_pressed(egui::Key::F1))
        {
            self.help_state.open = !self.help_state.open;
        }
        if !self.onnx_setup_modal_open
            && !disclaimer_open
            && !self.update_modal_open
            && ctx.input(|i| i.key_pressed(egui::Key::F3))
        {
            match self.active_tab {
                ActiveTab::Library => self.library_state.focus_search_requested = true,
                ActiveTab::SonicMap => self.sonic_map_state.focus_search_requested = true,
                ActiveTab::AiDetector => self.ai_state.focus_search_requested = true,
                ActiveTab::ReGenre => self.regene_state.focus_search_requested = true,
                ActiveTab::Dashboard => self.activity_focus_search_requested = true,
                ActiveTab::Settings => self.settings_state.focus_search_requested = true,
                _ => {}
            }
        }

        let any_modal_or_menu_open = self.onnx_setup_modal_open
            || disclaimer_open
            || self.update_modal_open
            || self.pending_watch_safety.is_some()
            || self.pending_output_switch.is_some()
            || self.now_playing_tag_editor.is_some()
            || !self.library_state.assign_target_track_ids.is_empty()
            || self.library_state.tag_editor.is_some()
            || self.library_state.confirm_permanent_ids.is_some()
            || !self.regene_state.override_target_proposal_ids.is_empty()
            || self.regene_state.add_quick_pill_open
            || self.regene_state.tag_editor.is_some()
            || self.regene_state.context_menu.is_some()
            || self.ai_state.confirm_permanent_ids.is_some()
            || self.playlist_state.track_context_menu.is_some()
            || self.playlist_state.overview_context_menu.is_some()
            || self.playlist_state.save_as_open
            || self.playlist_state.export_modal_open
            || self.playlist_state.confirm_delete_id.is_some();

        if !ctx.wants_keyboard_input() && !any_modal_or_menu_open {
            let switched_tab = ctx.input(|i| {
                if i.modifiers.shift
                    || i.modifiers.ctrl
                    || i.modifiers.command
                    || i.modifiers.alt
                {
                    return None;
                }
                for (num, key) in [
                    (1u8, egui::Key::Num1),
                    (2u8, egui::Key::Num2),
                    (3u8, egui::Key::Num3),
                    (4u8, egui::Key::Num4),
                    (5u8, egui::Key::Num5),
                    (6u8, egui::Key::Num6),
                ] {
                    if i.key_pressed(key) {
                        return tab_for_number_key(num, self.config.is_in_place_mode());
                    }
                }
                None
            });
            if let Some(target_tab) = switched_tab {
                self.active_tab = target_tab;
            }

            let (undo_shortcut, redo_shortcut, toggle_split_focus, ctrl_pl_slot, alt_pl_slot) =
                ctx.input(|i| {
                    let ctrl = i.modifiers.ctrl || i.modifiers.command;
                    let undo = ctrl
                        && !i.modifiers.alt
                        && !i.modifiers.shift
                        && i.key_pressed(egui::Key::Z);
                    let redo = ctrl
                        && !i.modifiers.alt
                        && (i.key_pressed(egui::Key::Y)
                            || (i.modifiers.shift && i.key_pressed(egui::Key::Z)));
                    let no_mods = !i.modifiers.ctrl
                        && !i.modifiers.command
                        && !i.modifiers.alt
                        && !i.modifiers.shift;
                    let cycle_focus = no_mods
                        && (i.key_pressed(egui::Key::F6) || i.key_pressed(egui::Key::Tab))
                        && self.config.playlist_panel_open
                        && matches!(
                            self.active_tab,
                            ActiveTab::Library
                                | ActiveTab::SonicMap
                                | ActiveTab::ReGenre
                                | ActiveTab::AiDetector
                        );
                    let mut ctrl_slot = None;
                    let mut alt_slot = None;
                    if !i.modifiers.shift {
                        for key in [
                            egui::Key::Num1,
                            egui::Key::Num2,
                            egui::Key::Num3,
                            egui::Key::Num4,
                            egui::Key::Num5,
                            egui::Key::Num6,
                            egui::Key::Num7,
                            egui::Key::Num8,
                            egui::Key::Num9,
                            egui::Key::Num0,
                        ] {
                            if i.key_pressed(key) {
                                if let Some(slot) = digit_slot_for_key(key) {
                                    if ctrl && !i.modifiers.alt {
                                        ctrl_slot = Some(slot);
                                    } else if i.modifiers.alt && !ctrl {
                                        alt_slot = Some(slot);
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    (undo, redo, cycle_focus, ctrl_slot, alt_slot)
                });
            if toggle_split_focus {
                set_set_builder_focused(ctx, !is_set_builder_focused(ctx));
            }
            if let Some(slot) = alt_pl_slot {
                self.select_playlist_slot(slot);
            }
            if let Some(slot) = ctrl_pl_slot {
                let targets = self.resolve_quick_playlist_target_ids(ctx);
                self.send_tracks_to_playlist_slot(slot, &targets);
            }
            if undo_shortcut && !self.history.undo_stack.is_empty() {
                self.trigger_undo_steps(1);
            } else if redo_shortcut && !self.history.redo_stack.is_empty() {
                self.trigger_redo_steps(1);
            }
        }

        // Sync active tab to the current interactive tour step if specified.
        if let Some(tour) = self.help_state.active_tour {
            let steps = tour.track.steps();
            if let Some(step) = steps.get(tour.step) {
                if let Some(target_tab) = step.target_tab {
                    if target_tab != ActiveTab::ZipCleanup || !self.config.is_in_place_mode() {
                        if target_tab == ActiveTab::Settings
                            && self.active_tab != ActiveTab::Settings
                        {
                            self.previous_tab_before_settings = self.active_tab;
                        }
                        self.active_tab = target_tab;
                    }
                }
            }
        }

        if let Some(finished_id) = self.audio.poll() {
            if self.config.continuous_autoplay {
                if let Some((next_id, source)) = self.audio.play_next_in_queue(finished_id) {
                    match source {
                        PlaybackSource::Library => {
                            self.library_state.pending_autoplay_focus_id = Some(next_id);
                        }
                        PlaybackSource::ReGenre => {
                            self.regene_state.pending_autoplay_focus_id = Some(next_id);
                        }
                        PlaybackSource::AiDetector => {
                            self.ai_state.pending_autoplay_focus_id = Some(next_id);
                        }
                        PlaybackSource::SonicMap => {
                            self.sonic_map_state.pending_autoplay_focus_id = Some(next_id);
                        }
                        PlaybackSource::Playlist => {
                            self.playlist_state.pending_autoplay_focus_id = Some(next_id);
                        }
                    }
                }
            }
        }
        if self.audio.current_track_id().is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if let Some(err) = self.audio.take_error() {
            self.last_error = Some(err);
        }
        self.pump_engine_events();
        self.sync_now_playing_track();

        if let Some(exe_path) = self.pending_restart_exe.take() {
            self.audio.stop();
            self.engine.shutdown(Duration::from_secs(2));
            let _ = std::process::Command::new(&exe_path).spawn();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if !self.startup_update_check_sent && !self.onnx_setup_modal_open && !disclaimer_open {
            self.startup_update_check_sent = true;
            if self.config.check_updates_on_startup {
                self.checking_for_updates = true;
                self.engine
                    .send(EngineCommand::CheckForUpdates { manual: false });
            }
        }

        self.render_now_playing_bottom_panel(ctx);

        let help_action =
            render_help_drawer(ctx, self.active_tab, &self.config, &mut self.help_state);
        match help_action {
            HelpAction::None => {}
            HelpAction::StartTour(track) => {
                self.help_state.active_tour = Some(ActiveTour { track, step: 0 });
            }
            HelpAction::CloseDrawer => {
                self.help_state.open = false;
            }
            HelpAction::MarkTourFinished => {}
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_top_controls(ui);
            self.render_telemetry_strip(ui);
            self.render_nav_tabs(ui);

            match self.active_tab {
                ActiveTab::Dashboard => {
                    let merge_task = self
                        .tasks
                        .get(&task_kind_key(TaskKind::MergingGenreFolders))
                        .cloned();
                    let dash_scope = ui.scope(|ui| {
                        render_dashboard(
                            ui,
                            &mut self.config,
                            &self.stats,
                            &self.genres,
                            self.legacy_root_genre_count,
                            self.errored_zip_count,
                            self.regene_counts.pending,
                            merge_task.as_ref(),
                            &self.activity,
                            &mut self.activity_filter,
                            &mut self.activity_focus_search_requested,
                            &mut self.dashboard_state,
                            &self.engine,
                        )
                    });
                    self.tour_anchors
                        .record(TourAnchor::DashboardContent, dash_scope.response.rect);
                    let dash_outcome = dash_scope.inner;
                    let mut cfg_dirty = dash_outcome.config_changed;
                    match dash_outcome.action {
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
                        DashboardAction::OpenReGenre => {
                            self.active_tab = ActiveTab::ReGenre;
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
                            cfg_dirty = true;
                        }
                        DashboardAction::TidyOutputFolders => {
                            self.audio.stop();
                            self.engine.send(EngineCommand::TidyOutputFolders);
                        }
                        DashboardAction::ClearActivityLog => {
                            self.engine.send(EngineCommand::ClearActivityLog);
                        }
                    }
                    for req in dash_outcome.merge_genres {
                        if req.add_alias {
                            let key = req.source_genre.trim().to_lowercase();
                            let val = req.target_genre.trim().to_string();
                            if !key.is_empty() && !val.is_empty() {
                                self.config.genre_aliases.insert(key, val);
                                cfg_dirty = true;
                            }
                        }
                        if self.config.clear_genre_family_override(&req.source_genre) {
                            cfg_dirty = true;
                        }
                        if let Some(playing_id) = self.audio.current_track_id() {
                            if let Ok(Some(playing_track)) = self.db.get_track_by_id(playing_id) {
                                if playing_track.genre.eq_ignore_ascii_case(&req.source_genre) {
                                    self.audio.stop();
                                }
                            }
                        }
                        self.engine.send(EngineCommand::MergeGenreFolder {
                            source_genre: req.source_genre,
                            target_genre: req.target_genre,
                            write_tags: req.write_tags,
                        });
                    }
                    if dash_outcome.cleanup_empty_folders {
                        self.engine.send(EngineCommand::CleanupEmptyGenreFolders);
                    }
                    if cfg_dirty {
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                    }
                }
                ActiveTab::ZipCleanup => {
                    let zip_scope = ui.scope(|ui| {
                        render_zip_cleanup(
                            ui,
                            &self.config,
                            &self.ambiguous_zips,
                            &self.pending_zips,
                            &mut self.zip_state,
                            &self.engine,
                        );
                    });
                    self.tour_anchors
                        .record(TourAnchor::ZipCleanupArea, zip_scope.response.rect);
                }
                ActiveTab::Library => {
                    let is_rescanning_db = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::RescanningDb));
                    let is_scanning_duplicates = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::ScanningDuplicates));
                    let is_exporting_playlist = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::ExportingPlaylist));
                    let panel_was_open = self.config.playlist_panel_open;
                    let mut panel_cfg_changed = false;
                    let mut reload_playlists = false;

                    let screen_w = ctx.screen_rect().width();
                    let suspend_playlist_for_help =
                        self.help_state.open && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH;
                    let show_playlist_panel = panel_was_open && !suspend_playlist_for_help;

                    let mut side_rect: Option<egui::Rect> = None;
                    let mut p_outcome: Option<PlaylistPanelOutcome> = None;
                    if show_playlist_panel {
                        let (min_w, max_w, default_w) =
                            playlist_side_panel_bounds(ui.available_width(), 340.0, 380.0);
                        let sp_resp = egui::SidePanel::right("library_playlist_panel")
                            .resizable(true)
                            .default_width(default_w)
                            .min_width(min_w)
                            .max_width(max_w)
                            .show_inside(ui, |ui| {
                                let last_undo_lbl =
                                    self.history.undo_stack.last().map(|u| u.label.as_str());
                                render_playlist_panel(
                                    ui,
                                    &mut self.config,
                                    &self.db,
                                    &self.playlists,
                                    &self.playlist_draft_tracks,
                                    is_exporting_playlist,
                                    last_undo_lbl,
                                    &mut self.playlist_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        side_rect = Some(sp_resp.response.rect);
                        panel_cfg_changed |= sp_resp.inner.config_changed;
                        reload_playlists |= sp_resp.inner.reload_playlists;
                        p_outcome = Some(sp_resp.inner);
                    } else if is_set_builder_focused(ctx) {
                        set_set_builder_focused(ctx, false);
                    }

                    let active_set_name = self.playlist_state.active_name.clone();
                    let outcome = if show_playlist_panel {
                        let cp_resp = egui::CentralPanel::default()
                            .frame(egui::Frame::none())
                            .show_inside(ui, |ui| {
                                render_library(
                                    ui,
                                    &mut self.config,
                                    &self.tracks,
                                    &self.genres,
                                    &self.ai_badges,
                                    self.duplicate_report.as_ref(),
                                    is_rescanning_db,
                                    is_scanning_duplicates,
                                    &active_set_name,
                                    show_playlist_panel,
                                    &mut self.library_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        self.tour_anchors
                            .record(TourAnchor::LibraryControls, cp_resp.response.rect);
                        if let Some(s_rect) = side_rect {
                            self.update_split_panel_focus(ctx, s_rect, cp_resp.response.rect);
                        }
                        if let Some(p_out) = p_outcome {
                            self.handle_playlist_panel_outcome(ctx, p_out, &mut reload_playlists);
                        }
                        cp_resp.inner
                    } else {
                        let lib_scope = ui.scope(|ui| {
                            render_library(
                                ui,
                                &mut self.config,
                                &self.tracks,
                                &self.genres,
                                &self.ai_badges,
                                self.duplicate_report.as_ref(),
                                is_rescanning_db,
                                is_scanning_duplicates,
                                &active_set_name,
                                show_playlist_panel,
                                &mut self.library_state,
                                &mut self.audio,
                                &self.engine,
                            )
                        });
                        self.tour_anchors
                            .record(TourAnchor::LibraryControls, lib_scope.response.rect);
                        lib_scope.inner
                    };

                    if outcome.toggle_playlist_panel {
                        if suspend_playlist_for_help && panel_was_open {
                            self.help_state.open = false;
                        } else {
                            self.config.playlist_panel_open = !self.config.playlist_panel_open;
                            if self.config.playlist_panel_open
                                && self.help_state.open
                                && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH
                            {
                                self.help_state.open = false;
                            }
                            panel_cfg_changed = true;
                        }
                    }
                    if !outcome.add_to_playlist_ids.is_empty() {
                        let (added, skipped) =
                            self.add_tracks_to_active_set_with_undo(&outcome.add_to_playlist_ids);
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
                    if !outcome.analyze_genre_track_ids.is_empty() {
                        if self.regene_model_installed {
                            let count = outcome.analyze_genre_track_ids.len();
                            self.engine.send(EngineCommand::RunReGenreAnalysis {
                                scope: ReGenreScope::TrackIds(outcome.analyze_genre_track_ids),
                                min_confidence: self.regene_state.min_confidence,
                                force_reanalyze: true,
                            });
                            self.last_summary_text = Some(format!(
                                "Analyzing genre for {count} selected track(s) in Re-genre Lab…"
                            ));
                        } else {
                            self.onnx_setup_error = None;
                            self.onnx_setup_modal_open = true;
                            self.last_summary_text = Some(
                                "Download the Discogs-EffNet400 ONNX model to analyze track genres."
                                    .to_string(),
                            );
                        }
                    }
                    if !outcome.analyze_ai_track_ids.is_empty() {
                        if self.ai_model_installed {
                            let count = outcome.analyze_ai_track_ids.len();
                            self.engine.send(EngineCommand::RunAiDetection {
                                scope: ReGenreScope::TrackIds(outcome.analyze_ai_track_ids),
                                force_rescan: true,
                            });
                            self.last_summary_text = Some(format!(
                                "Scanning {count} selected track(s) in AI Detector…"
                            ));
                        } else {
                            self.onnx_setup_error = None;
                            self.onnx_setup_modal_open = true;
                            self.last_summary_text = Some(
                                "Download the AI Detector ONNX model to scan tracks for AI."
                                    .to_string(),
                            );
                        }
                    }
                    if outcome.query_changed {
                        self.refresh_tracks_only();
                    }
                    if reload_playlists {
                        self.refresh_playlists_only();
                    }
                }
                ActiveTab::SonicMap => {
                    let is_building_map = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::AnalyzingSonicMap));
                    let is_exporting_playlist = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::ExportingPlaylist));
                    let panel_was_open = self.config.playlist_panel_open;
                    let mut panel_cfg_changed = false;
                    let mut reload_playlists = false;

                    let screen_w = ctx.screen_rect().width();
                    let suspend_playlist_for_help =
                        self.help_state.open && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH;
                    let show_playlist_panel = panel_was_open && !suspend_playlist_for_help;

                    let mut side_rect: Option<egui::Rect> = None;
                    let mut p_outcome: Option<PlaylistPanelOutcome> = None;
                    if show_playlist_panel {
                        let (min_w, max_w, default_w) =
                            playlist_side_panel_bounds(ui.available_width(), 340.0, 380.0);
                        let sp_resp = egui::SidePanel::right("sonic_map_playlist_panel")
                            .resizable(true)
                            .default_width(default_w)
                            .min_width(min_w)
                            .max_width(max_w)
                            .show_inside(ui, |ui| {
                                let last_undo_lbl =
                                    self.history.undo_stack.last().map(|u| u.label.as_str());
                                render_playlist_panel(
                                    ui,
                                    &mut self.config,
                                    &self.db,
                                    &self.playlists,
                                    &self.playlist_draft_tracks,
                                    is_exporting_playlist,
                                    last_undo_lbl,
                                    &mut self.playlist_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        side_rect = Some(sp_resp.response.rect);
                        panel_cfg_changed |= sp_resp.inner.config_changed;
                        reload_playlists |= sp_resp.inner.reload_playlists;
                        p_outcome = Some(sp_resp.inner);
                    } else if is_set_builder_focused(ctx) {
                        set_set_builder_focused(ctx, false);
                    }

                    let active_set_name = self.playlist_state.active_name.clone();
                    let active_set_color = self.active_playlist_color();
                    let outcome = if show_playlist_panel {
                        let cp_resp = egui::CentralPanel::default()
                            .frame(egui::Frame::none())
                            .show_inside(ui, |ui| {
                                render_sonic_map(
                                    ui,
                                    &mut self.config,
                                    &self.sonic_map_points,
                                    self.sonic_map_coverage,
                                    &self.genres,
                                    &self.playlists,
                                    &active_set_name,
                                    &self.playlist_state.draft_track_ids,
                                    active_set_color,
                                    self.regene_model_installed,
                                    show_playlist_panel,
                                    is_building_map,
                                    &mut self.sonic_map_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        if let Some(s_rect) = side_rect {
                            self.update_split_panel_focus(ctx, s_rect, cp_resp.response.rect);
                        }
                        if let Some(p_out) = p_outcome {
                            self.handle_playlist_panel_outcome(ctx, p_out, &mut reload_playlists);
                        }
                        cp_resp.inner
                    } else {
                        render_sonic_map(
                            ui,
                            &mut self.config,
                            &self.sonic_map_points,
                            self.sonic_map_coverage,
                            &self.genres,
                            &self.playlists,
                            &active_set_name,
                            &self.playlist_state.draft_track_ids,
                            active_set_color,
                            self.regene_model_installed,
                            show_playlist_panel,
                            is_building_map,
                            &mut self.sonic_map_state,
                            &mut self.audio,
                            &self.engine,
                        )
                    };

                    if outcome.toggle_playlist_panel {
                        if suspend_playlist_for_help && panel_was_open {
                            self.help_state.open = false;
                        } else {
                            self.config.playlist_panel_open = !self.config.playlist_panel_open;
                            if self.config.playlist_panel_open
                                && self.help_state.open
                                && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH
                            {
                                self.help_state.open = false;
                            }
                            panel_cfg_changed = true;
                        }
                    }
                    if !outcome.add_to_current_playlist_ids.is_empty() {
                        let single_name = if outcome.add_to_current_playlist_ids.len() == 1 {
                            let tid = outcome.add_to_current_playlist_ids[0];
                            self.sonic_map_points.iter().find(|p| p.track_id == tid).map(|p| {
                                match (&p.artist, &p.title) {
                                    (Some(a), Some(t)) if !a.trim().is_empty() && !t.trim().is_empty() => {
                                        format!("{} - {}", a.trim(), t.trim())
                                    }
                                    (_, Some(t)) if !t.trim().is_empty() => t.trim().to_string(),
                                    _ => p.file_name.clone(),
                                }
                            })
                        } else {
                            None
                        };
                        let (added, skipped) = self
                            .add_tracks_to_active_set_with_undo(&outcome.add_to_current_playlist_ids);
                        let target_name = &self.playlist_state.active_name;
                        let msg = match (added, skipped, single_name) {
                            (0, _, Some(name)) => format!("Already in \"{target_name}\": {name}"),
                            (0, _, None) => format!("Track(s) already in \"{target_name}\""),
                            (1, 0, Some(name)) => format!("Added \"{name}\" -> \"{target_name}\""),
                            (a, 0, _) => format!("Added {a} track(s) -> \"{target_name}\""),
                            (a, s, _) => {
                                format!("Added {a} track(s) -> \"{target_name}\" ({s} already in set)")
                            }
                        };
                        self.playlist_state.status_banner = Some(msg.clone());
                        self.sonic_map_state.show_toast(msg);
                        if outcome.open_playlist_panel && !self.config.playlist_panel_open {
                            self.config.playlist_panel_open = true;
                            panel_cfg_changed = true;
                        }
                        reload_playlists = true;
                    }
                    if let Some((pl_id, pl_name, ids)) = outcome.add_to_existing_playlist {
                        match self.append_tracks_to_existing_playlist_with_undo(pl_id, &pl_name, &ids) {
                            Ok((added, skipped)) => {
                                let msg = match (added, skipped) {
                                    (0, _) => format!("Already in \"{pl_name}\""),
                                    (a, 0) => format!("Added {a} track(s) -> \"{pl_name}\""),
                                    (a, s) => {
                                        format!("Added {a} track(s) -> \"{pl_name}\" ({s} skipped)")
                                    }
                                };
                                self.sonic_map_state.show_toast(msg);
                                reload_playlists = true;
                            }
                            Err(err) => {
                                self.last_error = Some(format!(
                                    "Could not add to playlist \"{pl_name}\": {err}"
                                ));
                            }
                        }
                    }
                    if let Some((pl_name, ids)) = outcome.create_playlist_with_tracks {
                        match self.create_playlist_with_tracks_and_undo(&pl_name, &ids) {
                            Ok(_) => {
                                self.sonic_map_state.show_toast(format!(
                                    "Created playlist \"{pl_name}\" ({} track(s))",
                                    ids.len()
                                ));
                                reload_playlists = true;
                            }
                            Err(err) => {
                                self.last_error = Some(format!(
                                    "Could not create playlist \"{pl_name}\": {err}"
                                ));
                            }
                        }
                    }
                    if !outcome.edit_tags_track_ids.is_empty() {
                        let recs = self
                            .db
                            .get_tracks_by_ids(&outcome.edit_tags_track_ids)
                            .unwrap_or_default();
                        open_tag_editor(
                            &mut self.sonic_map_state.tag_editor,
                            &recs,
                            &outcome.edit_tags_track_ids,
                        );
                    }
                    if !outcome.analyze_genre_track_ids.is_empty() {
                        if self.regene_model_installed {
                            let count = outcome.analyze_genre_track_ids.len();
                            self.engine.send(EngineCommand::RunReGenreAnalysis {
                                scope: ReGenreScope::TrackIds(outcome.analyze_genre_track_ids),
                                min_confidence: self.regene_state.min_confidence,
                                force_reanalyze: true,
                            });
                            let msg = format!(
                                "Analyzing genre for {count} track(s) in Re-genre Lab..."
                            );
                            self.last_summary_text = Some(msg.clone());
                            self.sonic_map_state.show_toast(msg);
                        } else {
                            self.onnx_setup_error = None;
                            self.onnx_setup_modal_open = true;
                            self.last_summary_text = Some(
                                "Download the Discogs-EffNet400 ONNX model to analyze track genres."
                                    .to_string(),
                            );
                        }
                    }
                    if !outcome.analyze_ai_track_ids.is_empty() {
                        if self.ai_model_installed {
                            let count = outcome.analyze_ai_track_ids.len();
                            self.engine.send(EngineCommand::RunAiDetection {
                                scope: ReGenreScope::TrackIds(outcome.analyze_ai_track_ids),
                                force_rescan: true,
                            });
                            let msg = format!("Scanning {count} track(s) in AI Detector...");
                            self.last_summary_text = Some(msg.clone());
                            self.sonic_map_state.show_toast(msg);
                        } else {
                            self.onnx_setup_error = None;
                            self.onnx_setup_modal_open = true;
                            self.last_summary_text = Some(
                                "Download the AI Detector ONNX model to scan tracks for AI."
                                    .to_string(),
                            );
                        }
                    }
                    if let Some(query) = outcome.locate_in_library {
                        self.library_state.search = query;
                        self.library_state.filter = TrackFilter::All;
                        self.library_state.genre_filters.clear();
                        self.library_state.exclude_genre_filters = false;
                        self.active_tab = ActiveTab::Library;
                        self.refresh_tracks_only();
                    }
                    if outcome.config_changed || panel_cfg_changed {
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                    }
                    if reload_playlists {
                        self.refresh_playlists_only();
                    }
                }
                ActiveTab::Settings => {
                    let is_rescanning_db = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::RescanningDb));
                    let avail_upd_ver = self
                        .available_update
                        .as_ref()
                        .map(|u| u.latest_version.clone());
                    if render_settings(
                        ui,
                        &mut self.config,
                        &mut self.settings_state,
                        self.scanned_history_count,
                        self.legacy_root_genre_count,
                        is_rescanning_db,
                        !self.is_scanning,
                        self.regene_model_installed,
                        self.ai_model_installed,
                        self.checking_for_updates,
                        avail_upd_ver.as_deref(),
                        self.update_status_msg.as_deref(),
                        &mut self.audio,
                        &self.engine,
                    ) {
                        self.refresh_catalog_views();
                    }
                    if let Some(track) = self.settings_state.replay_tour_requested.take() {
                        self.help_state.active_tour = Some(ActiveTour { track, step: 0 });
                    }
                    if self.settings_state.open_help_drawer_requested {
                        self.settings_state.open_help_drawer_requested = false;
                        self.help_state.open = true;
                    }
                    if self.settings_state.check_updates_requested {
                        self.settings_state.check_updates_requested = false;
                        self.checking_for_updates = true;
                        self.update_status_msg = Some("Checking GitHub Releases…".to_string());
                        self.engine
                            .send(EngineCommand::CheckForUpdates { manual: true });
                    }
                    if self.settings_state.open_update_modal_requested {
                        self.settings_state.open_update_modal_requested = false;
                        if self.available_update.is_some() {
                            self.update_modal_open = true;
                        }
                    }
                    if self.settings_state.open_onnx_setup_requested {
                        self.settings_state.open_onnx_setup_requested = false;
                        self.onnx_setup_error = None;
                        self.onnx_setup_modal_open = true;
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
                    let is_analyzing_audio = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::AnalyzingAudio));
                    let apply_progress = self
                        .tasks
                        .get(&task_kind_key(TaskKind::ApplyingReGenre))
                        .cloned();
                    let is_exporting_playlist = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::ExportingPlaylist));
                    let panel_was_open = self.config.playlist_panel_open;
                    let mut panel_cfg_changed = false;
                    let mut reload_playlists = false;

                    let screen_w = ctx.screen_rect().width();
                    let suspend_playlist_for_help =
                        self.help_state.open && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH;
                    let show_playlist_panel = panel_was_open && !suspend_playlist_for_help;

                    let mut side_rect: Option<egui::Rect> = None;
                    let mut p_outcome: Option<PlaylistPanelOutcome> = None;
                    if show_playlist_panel {
                        let (min_w, max_w, default_w) =
                            playlist_side_panel_bounds(ui.available_width(), 340.0, 400.0);
                        let sp_resp = egui::SidePanel::right("regene_playlist_panel")
                            .resizable(true)
                            .default_width(default_w)
                            .min_width(min_w)
                            .max_width(max_w)
                            .show_inside(ui, |ui| {
                                let last_undo_lbl =
                                    self.history.undo_stack.last().map(|u| u.label.as_str());
                                render_playlist_panel(
                                    ui,
                                    &mut self.config,
                                    &self.db,
                                    &self.playlists,
                                    &self.playlist_draft_tracks,
                                    is_exporting_playlist,
                                    last_undo_lbl,
                                    &mut self.playlist_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        side_rect = Some(sp_resp.response.rect);
                        panel_cfg_changed |= sp_resp.inner.config_changed;
                        reload_playlists |= sp_resp.inner.reload_playlists;
                        p_outcome = Some(sp_resp.inner);
                    } else if is_set_builder_focused(ctx) {
                        set_set_builder_focused(ctx, false);
                    }

                    let active_set_name = self.playlist_state.active_name.clone();
                    let is_busy = self.is_scanning
                        || self.tasks.contains_key(&task_kind_key(TaskKind::AnalyzingAudio))
                        || self.tasks.contains_key(&task_kind_key(TaskKind::DownloadingModel))
                        || self.tasks.contains_key(&task_kind_key(TaskKind::ApplyingReGenre))
                        || self.tasks.contains_key(&task_kind_key(TaskKind::MergingGenreFolders))
                        || self.tasks.contains_key(&task_kind_key(TaskKind::TidyingFolders));
                    let rg_outcome = if show_playlist_panel {
                        let cp_resp = egui::CentralPanel::default()
                            .frame(egui::Frame::none())
                            .show_inside(ui, |ui| {
                                render_regene_tab(
                                    ui,
                                    &mut self.config,
                                    self.regene_model_installed,
                                    is_busy,
                                    is_analyzing_audio,
                                    apply_progress.as_ref(),
                                    &self.regene_counts,
                                    &self.regene_proposals,
                                    &self.genres,
                                    &self.playlists,
                                    &active_set_name,
                                    show_playlist_panel,
                                    &mut self.regene_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        self.tour_anchors
                            .record(TourAnchor::ReGenreControls, cp_resp.response.rect);
                        if let Some(s_rect) = side_rect {
                            self.update_split_panel_focus(ctx, s_rect, cp_resp.response.rect);
                        }
                        if let Some(p_out) = p_outcome {
                            self.handle_playlist_panel_outcome(ctx, p_out, &mut reload_playlists);
                        }
                        cp_resp.inner
                    } else {
                        let rg_scope = ui.scope(|ui| {
                            render_regene_tab(
                                ui,
                                &mut self.config,
                                self.regene_model_installed,
                                is_busy,
                                is_analyzing_audio,
                                apply_progress.as_ref(),
                                &self.regene_counts,
                                &self.regene_proposals,
                                &self.genres,
                                &self.playlists,
                                &active_set_name,
                                show_playlist_panel,
                                &mut self.regene_state,
                                &mut self.audio,
                                &self.engine,
                            )
                        });
                        self.tour_anchors
                            .record(TourAnchor::ReGenreControls, rg_scope.response.rect);
                        rg_scope.inner
                    };

                    if rg_outcome.toggle_playlist_panel {
                        if suspend_playlist_for_help && panel_was_open {
                            self.help_state.open = false;
                        } else {
                            self.config.playlist_panel_open = !self.config.playlist_panel_open;
                            if self.config.playlist_panel_open
                                && self.help_state.open
                                && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH
                            {
                                self.help_state.open = false;
                            }
                            panel_cfg_changed = true;
                        }
                    }
                    if rg_outcome.filter_changed {
                        self.refresh_regene_only();
                    }
                    if rg_outcome.config_changed || panel_cfg_changed {
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                    }
                    if !rg_outcome.edit_tags_track_ids.is_empty() {
                        let recs = self
                            .db
                            .get_tracks_by_ids(&rg_outcome.edit_tags_track_ids)
                            .unwrap_or_default();
                        open_tag_editor(
                            &mut self.regene_state.tag_editor,
                            &recs,
                            &rg_outcome.edit_tags_track_ids,
                        );
                    }
                    if !rg_outcome.add_to_playlist_ids.is_empty() {
                        let (added, skipped) =
                            self.add_tracks_to_active_set_with_undo(&rg_outcome.add_to_playlist_ids);
                        let target_name = &self.playlist_state.active_name;
                        let msg = match (added, skipped) {
                            (0, _) => format!("Track(s) already in \"{target_name}\""),
                            (a, 0) => format!("Added {a} track(s) -> \"{target_name}\""),
                            (a, s) => format!(
                                "Added {a} track(s) -> \"{target_name}\" ({s} already in set)"
                            ),
                        };
                        self.playlist_state.status_banner = Some(msg.clone());
                        self.last_summary_text = Some(msg);
                        if !self.config.playlist_panel_open {
                            self.config.playlist_panel_open = true;
                            self.engine
                                .send(EngineCommand::UpdateConfig(self.config.clone()));
                        }
                        reload_playlists = true;
                    }
                    if let Some((pl_id, pl_name, ids)) = rg_outcome.add_to_existing_playlist {
                        match self.append_tracks_to_existing_playlist_with_undo(pl_id, &pl_name, &ids) {
                            Ok((added, skipped)) => {
                                let msg = match (added, skipped) {
                                    (0, _) => format!("Already in \"{pl_name}\""),
                                    (a, 0) => format!("Added {a} track(s) -> \"{pl_name}\""),
                                    (a, s) => format!(
                                        "Added {a} track(s) -> \"{pl_name}\" ({s} skipped)"
                                    ),
                                };
                                self.last_summary_text = Some(msg);
                                reload_playlists = true;
                            }
                            Err(err) => {
                                self.last_error = Some(format!(
                                    "Could not add to playlist \"{pl_name}\": {err}"
                                ));
                            }
                        }
                    }
                    if let Some((pl_name, ids)) = rg_outcome.create_playlist_with_tracks {
                        match self.create_playlist_with_tracks_and_undo(&pl_name, &ids) {
                            Ok(_) => {
                                self.last_summary_text = Some(format!(
                                    "Created playlist \"{pl_name}\" ({} track(s))",
                                    ids.len()
                                ));
                                reload_playlists = true;
                            }
                            Err(err) => {
                                self.last_error = Some(format!(
                                    "Could not create playlist \"{pl_name}\": {err}"
                                ));
                            }
                        }
                    }
                    if reload_playlists {
                        self.refresh_playlists_only();
                    }
                    if !rg_outcome.analyze_ai_track_ids.is_empty() {
                        if self.ai_model_installed {
                            let count = rg_outcome.analyze_ai_track_ids.len();
                            self.engine.send(EngineCommand::RunAiDetection {
                                scope: ReGenreScope::TrackIds(rg_outcome.analyze_ai_track_ids),
                                force_rescan: true,
                            });
                            self.last_summary_text =
                                Some(format!("Scanning {count} track(s) in AI Detector..."));
                        } else {
                            self.onnx_setup_error = None;
                            self.onnx_setup_modal_open = true;
                            self.last_summary_text = Some(
                                "Download the AI Detector ONNX model to scan tracks for AI."
                                    .to_string(),
                            );
                        }
                    }
                }
                ActiveTab::AiDetector => {
                    let is_exporting_playlist = self
                        .tasks
                        .contains_key(&task_kind_key(TaskKind::ExportingPlaylist));
                    let panel_was_open = self.config.playlist_panel_open;
                    let mut panel_cfg_changed = false;
                    let mut reload_playlists = false;

                    let screen_w = ctx.screen_rect().width();
                    let suspend_playlist_for_help =
                        self.help_state.open && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH;
                    let show_playlist_panel = panel_was_open && !suspend_playlist_for_help;

                    let mut side_rect: Option<egui::Rect> = None;
                    let mut p_outcome: Option<PlaylistPanelOutcome> = None;
                    if show_playlist_panel {
                        let (min_w, max_w, default_w) =
                            playlist_side_panel_bounds(ui.available_width(), 340.0, 400.0);
                        let sp_resp = egui::SidePanel::right("ai_detect_playlist_panel")
                            .resizable(true)
                            .default_width(default_w)
                            .min_width(min_w)
                            .max_width(max_w)
                            .show_inside(ui, |ui| {
                                let last_undo_lbl =
                                    self.history.undo_stack.last().map(|u| u.label.as_str());
                                render_playlist_panel(
                                    ui,
                                    &mut self.config,
                                    &self.db,
                                    &self.playlists,
                                    &self.playlist_draft_tracks,
                                    is_exporting_playlist,
                                    last_undo_lbl,
                                    &mut self.playlist_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        side_rect = Some(sp_resp.response.rect);
                        panel_cfg_changed |= sp_resp.inner.config_changed;
                        reload_playlists |= sp_resp.inner.reload_playlists;
                        p_outcome = Some(sp_resp.inner);
                    } else if is_set_builder_focused(ctx) {
                        set_set_builder_focused(ctx, false);
                    }

                    let active_set_name = self.playlist_state.active_name.clone();
                    let is_busy = self.is_scanning
                        || self.tasks.contains_key(&task_kind_key(TaskKind::DetectingAi))
                        || self.tasks.contains_key(&task_kind_key(TaskKind::DownloadingAiModel))
                        || self.tasks.contains_key(&task_kind_key(TaskKind::ApplyingReGenre));
                    let ai_outcome = if show_playlist_panel {
                        let cp_resp = egui::CentralPanel::default()
                            .frame(egui::Frame::none())
                            .show_inside(ui, |ui| {
                                render_ai_detect_tab(
                                    ui,
                                    &mut self.config,
                                    self.ai_model_installed,
                                    is_busy,
                                    &self.ai_counts,
                                    &self.ai_rows,
                                    &self.genres,
                                    &active_set_name,
                                    show_playlist_panel,
                                    &mut self.ai_state,
                                    &mut self.audio,
                                    &self.engine,
                                )
                            });
                        self.tour_anchors
                            .record(TourAnchor::AiDetectorControls, cp_resp.response.rect);
                        if let Some(s_rect) = side_rect {
                            self.update_split_panel_focus(ctx, s_rect, cp_resp.response.rect);
                        }
                        if let Some(p_out) = p_outcome {
                            self.handle_playlist_panel_outcome(ctx, p_out, &mut reload_playlists);
                        }
                        cp_resp.inner
                    } else {
                        let ai_scope = ui.scope(|ui| {
                            render_ai_detect_tab(
                                ui,
                                &mut self.config,
                                self.ai_model_installed,
                                is_busy,
                                &self.ai_counts,
                                &self.ai_rows,
                                &self.genres,
                                &active_set_name,
                                show_playlist_panel,
                                &mut self.ai_state,
                                &mut self.audio,
                                &self.engine,
                            )
                        });
                        self.tour_anchors
                            .record(TourAnchor::AiDetectorControls, ai_scope.response.rect);
                        ai_scope.inner
                    };

                    if ai_outcome.toggle_playlist_panel {
                        if suspend_playlist_for_help && panel_was_open {
                            self.help_state.open = false;
                        } else {
                            self.config.playlist_panel_open = !self.config.playlist_panel_open;
                            if self.config.playlist_panel_open
                                && self.help_state.open
                                && screen_w < DUAL_RIGHT_PANEL_MIN_WIDTH
                            {
                                self.help_state.open = false;
                            }
                            panel_cfg_changed = true;
                        }
                    }
                    if !ai_outcome.add_to_playlist_ids.is_empty() {
                        let (added, skipped) =
                            self.add_tracks_to_active_set_with_undo(&ai_outcome.add_to_playlist_ids);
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
                    if ai_outcome.query_changed {
                        self.refresh_ai_only();
                    }
                    if ai_outcome.config_changed || panel_cfg_changed {
                        self.engine
                            .send(EngineCommand::UpdateConfig(self.config.clone()));
                    }
                    if reload_playlists {
                        self.refresh_playlists_only();
                    }
                }
            }
        });

        render_track_drag_ghost(ctx);

        if render_shared_tag_editor_modal(
            ctx,
            &mut self.config,
            &self.genres,
            &mut self.now_playing_tag_editor,
            &mut self.audio,
            &self.engine,
        ) {
            self.engine
                .send(EngineCommand::UpdateConfig(self.config.clone()));
        }

        self.render_onnx_setup_modal(ctx);
        if !self.onnx_setup_modal_open {
            self.render_first_run_disclaimer_modal(ctx);
        }
        self.render_watch_safety_modal(ctx);
        self.render_output_switch_modal(ctx);
        self.render_history_popover(ctx);
        if !self.onnx_setup_modal_open && !disclaimer_open {
            self.render_update_modal(ctx);
        }

        if !self.onnx_setup_modal_open && !disclaimer_open && !self.update_modal_open {
            if let HelpAction::MarkTourFinished = render_tour_overlay(
                ctx,
                &self.tour_anchors,
                self.config.is_in_place_mode(),
                &mut self.help_state,
            ) {
                if self.config.tour_completed_version < CURRENT_TOUR_VERSION {
                    self.config.tour_completed_version = CURRENT_TOUR_VERSION;
                    self.engine
                        .send(EngineCommand::UpdateConfig(self.config.clone()));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.audio.shutdown();
        self.engine.shutdown(Duration::from_secs(2));
    }
}

fn folder_picker_row(
    ui: &mut Ui,
    label: &str,
    slot: &mut Option<PathBuf>,
    max_path_w: f32,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let display = slot
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Not selected…".to_string());
        let path_color = if slot.is_some() {
            text_primary()
        } else {
            accent_amber()
        };

        ui.label(RichText::new(label).size(12.0).color(text_muted()));
        let path_galley = ui.painter().layout_no_wrap(
            display.clone(),
            egui::FontId::proportional(12.0),
            path_color,
        );
        let path_w = (path_galley.size().x + 2.0).min(max_path_w);
        ui.add_sized(
            egui::vec2(path_w, 20.0),
            egui::Label::new(RichText::new(&display).size(12.0).color(path_color)).truncate(),
        )
        .on_hover_text(&display);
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
        if let Some(ref path) = slot {
            if ui_icon_button(ui, UiIcon::OpenFolder, egui::Vec2::splat(20.0), text_muted())
                .on_hover_text("Open in Explorer")
                .clicked()
            {
                open_in_explorer(path);
            }
        }
    });
    changed
}

fn render_telemetry_alert_buttons(
    ui: &mut Ui,
    is_muted: bool,
    ambiguous_count: usize,
    pending_count: usize,
) -> (bool, bool) {
    let mut toggle_mute = false;
    let mut open_zip_tab = false;
    if is_muted
        && ui
            .button(
                RichText::new("🔇 Muted (M)")
                    .strong()
                    .color(accent_amber()),
            )
            .on_hover_text("Click or press M to unmute preview audio")
            .clicked()
    {
        toggle_mute = true;
    }
    if ambiguous_count > 0
        && ui
            .button(
                RichText::new(format!(
                    "❓ {} ZIP(s) need classification",
                    ambiguous_count
                ))
                .strong()
                .color(accent_red()),
            )
            .clicked()
    {
        open_zip_tab = true;
    }
    if pending_count > 0
        && ui
            .button(
                RichText::new(format!(
                    "📦 {} ZIP(s) verified - Review & Delete",
                    pending_count
                ))
                .strong()
                .color(accent_amber()),
            )
            .clicked()
    {
        open_zip_tab = true;
    }
    (toggle_mute, open_zip_tab)
}

fn render_disk_gauge(ui: &mut Ui, label: &str, status: &DiskStatus) {
    let used_frac = if status.total_bytes > 0 {
        1.0 - (status.available_bytes as f32 / status.total_bytes as f32)
    } else {
        0.0
    };
    let color = match status.health {
        DiskHealth::Ok => accent_emerald(),
        DiskHealth::Warning => accent_amber(),
        DiskHealth::Critical => accent_red(),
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
            .size(11.5)
            .color(color),
        );
        ui.add(
            ProgressBar::new(used_frac.clamp(0.0, 1.0))
                .fill(color)
                .desired_width(60.0)
                .desired_height(8.0),
        );
    });
}

impl MuzJetterApp {
    fn trigger_undo_steps(&mut self, steps: usize) {
        if steps == 0 || self.history.undo_stack.is_empty() {
            return;
        }
        if let Some(playing_id) = self.audio.current_track_id() {
            let touches_playing = self
                .history
                .undo_stack
                .iter()
                .rev()
                .take(steps)
                .any(|e| e.affected_track_ids.contains(&playing_id));
            if touches_playing {
                self.audio.stop();
            }
        }
        self.engine.send(EngineCommand::UndoSteps(steps));
    }

    fn trigger_redo_steps(&mut self, steps: usize) {
        if steps == 0 || self.history.redo_stack.is_empty() {
            return;
        }
        if let Some(playing_id) = self.audio.current_track_id() {
            let touches_playing = self
                .history
                .redo_stack
                .iter()
                .rev()
                .take(steps)
                .any(|e| e.affected_track_ids.contains(&playing_id));
            if touches_playing {
                self.audio.stop();
            }
        }
        self.engine.send(EngineCommand::RedoSteps(steps));
    }

    fn render_history_popover(&mut self, ctx: &egui::Context) {
        if !self.history_popover_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.history_popover_open = false;
            return;
        }
        let mut keep_open = true;
        let mut undo_n: Option<usize> = None;
        let mut redo_n: Option<usize> = None;
        let mut clear_hist = false;

        egui::Window::new("Action History (Undo / Redo)")
            .collapsible(false)
            .resizable(true)
            .default_size([420.0, 380.0])
            .anchor(egui::Align2::CENTER_TOP, [0.0, 56.0])
            .open(&mut keep_open)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let can_undo = !self.history.undo_stack.is_empty();
                    let can_redo = !self.history.redo_stack.is_empty();
                    if ui
                        .add_enabled(can_undo, egui::Button::new("↶ Undo (Ctrl+Z)"))
                        .clicked()
                    {
                        undo_n = Some(1);
                    }
                    if ui
                        .add_enabled(can_redo, egui::Button::new("↷ Redo (Ctrl+Y)"))
                        .clicked()
                    {
                        redo_n = Some(1);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(can_undo || can_redo, egui::Button::new("Clear History"))
                            .clicked()
                        {
                            clear_hist = true;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Click any entry to undo or redo multiple steps back/forward to that point.")
                        .size(11.5)
                        .color(text_muted()),
                );
                ui.separator();

                if self.history.undo_stack.is_empty() && self.history.redo_stack.is_empty() {
                    ui.label(
                        RichText::new("No undoable actions recorded in this session yet.")
                            .color(text_muted()),
                    );
                    return;
                }

                egui::ScrollArea::vertical()
                    .id_salt("history_popover_scroll")
                    .show(ui, |ui| {
                        if !self.history.redo_stack.is_empty() {
                            ui.label(
                                RichText::new("Redo Stack (future)")
                                    .size(11.5)
                                    .strong()
                                    .color(accent_amber()),
                            );
                            let rlen = self.history.redo_stack.len();
                            for (idx_from_oldest, item) in self.history.redo_stack.iter().enumerate() {
                                let steps = rlen - idx_from_oldest;
                                let txt = format!(
                                    "[{}]  {}  (Redo {steps} step{})",
                                    item.timestamp,
                                    item.label,
                                    if steps == 1 { "" } else { "s" }
                                );
                                if ui
                                    .selectable_label(false, RichText::new(txt).color(accent_amber()))
                                    .clicked()
                                {
                                    redo_n = Some(steps);
                                }
                            }
                            ui.add_space(4.0);
                        }

                        ui.horizontal(|ui| {
                            status_pill(ui, "Current State", accent_cyan());
                        });
                        ui.add_space(4.0);

                        if !self.history.undo_stack.is_empty() {
                            ui.label(
                                RichText::new("Undo Stack (most recent first)")
                                    .size(11.5)
                                    .strong()
                                    .color(accent_emerald()),
                            );
                            for (offset, item) in self.history.undo_stack.iter().rev().enumerate() {
                                let steps = offset + 1;
                                let txt = format!(
                                    "[{}]  {}  (Undo {steps} step{})",
                                    item.timestamp,
                                    item.label,
                                    if steps == 1 { "" } else { "s" }
                                );
                                if ui
                                    .selectable_label(
                                        offset == 0,
                                        RichText::new(txt).color(text_primary()),
                                    )
                                    .clicked()
                                {
                                    undo_n = Some(steps);
                                }
                            }
                        }
                    });
            });

        self.history_popover_open = keep_open;
        if clear_hist {
            self.engine.send(EngineCommand::ClearHistory);
        } else if let Some(n) = undo_n {
            self.trigger_undo_steps(n);
        } else if let Some(n) = redo_n {
            self.trigger_redo_steps(n);
        }
    }

    fn active_playlist_color(&self) -> Color32 {
        if let Some(pid) = self.playlist_state.active_playlist_id {
            if let Some(pl) = self.playlists.iter().find(|p| p.id == pid) {
                return playlist_display_color(pl);
            }
        }
        accent_cyan()
    }

    fn update_split_panel_focus(
        &self,
        ctx: &egui::Context,
        side_rect: egui::Rect,
        main_rect: egui::Rect,
    ) {
        if let Some(pos) = ctx.input(|i| {
            if i.pointer.primary_clicked() {
                i.pointer.interact_pos()
            } else {
                None
            }
        }) {
            if side_rect.contains(pos) {
                set_set_builder_focused(ctx, true);
            } else if main_rect.contains(pos) {
                set_set_builder_focused(ctx, false);
            }
        }
    }

    fn handle_playlist_panel_outcome(
        &mut self,
        ctx: &egui::Context,
        out: PlaylistPanelOutcome,
        reload_playlists: &mut bool,
    ) {
        if out.reload_playlists {
            *reload_playlists = true;
        }
        if let Some(tid) = out.locate_on_sonic_map {
            self.sonic_map_state.focused_track_id = Some(tid);
            self.sonic_map_state.cached_neighbors_for = None;
            self.sonic_map_state.pending_autoplay_focus_id = Some(tid);
            self.sonic_map_state.show_playlist_overlay = true;
            set_set_builder_focused(ctx, false);
            self.active_tab = ActiveTab::SonicMap;
        }
        if !out.pending_undo_entries.is_empty() {
            for entry in out.pending_undo_entries {
                self.engine.send(EngineCommand::RecordUndoEntry(entry));
            }
        }
        if out.trigger_undo && !self.history.undo_stack.is_empty() {
            self.trigger_undo_steps(1);
        }
        if !out.edit_tags_track_ids.is_empty() {
            let mut list = Vec::new();
            for &id in &out.edit_tags_track_ids {
                if let Some(t) = self
                    .playlist_draft_tracks
                    .iter()
                    .find(|t| t.id == id)
                    .or_else(|| self.tracks.iter().find(|t| t.id == id))
                    .cloned()
                {
                    list.push(t);
                } else if let Ok(fetched) = self.db.get_tracks_by_ids(&[id]) {
                    list.extend(fetched);
                }
            }
            if !list.is_empty() {
                open_tag_editor(&mut self.now_playing_tag_editor, &list, &out.edit_tags_track_ids);
            }
        }
    }

    fn resolve_quick_playlist_target_ids(&self, ctx: &egui::Context) -> Vec<i64> {
        let playing_id = self.audio.current_track_id();
        if self.config.playlist_panel_open && is_set_builder_focused(ctx) {
            if !self.config.set_builder_show_playlists {
                return resolve_selection_or_playing(
                    &self.playlist_state.draft_track_ids,
                    &self.playlist_state.selection,
                    playing_id,
                );
            }
            return playing_id.into_iter().collect();
        }
        match self.active_tab {
            ActiveTab::Library => resolve_selection_or_playing(
                &self.library_state.last_visible_ids,
                &self.library_state.selection,
                playing_id,
            ),
            ActiveTab::ReGenre => resolve_selection_or_playing(
                &self.regene_state.last_visible_ids,
                &self.regene_state.selection,
                playing_id,
            ),
            ActiveTab::AiDetector => resolve_selection_or_playing(
                &self.ai_state.last_visible_ids,
                &self.ai_state.selection,
                playing_id,
            ),
            ActiveTab::SonicMap => {
                if !self.sonic_map_state.lasso_selected_ids.is_empty() {
                    self.sonic_map_state.lasso_selected_ids.clone()
                } else if let Some(fid) = self.sonic_map_state.focused_track_id {
                    vec![fid]
                } else {
                    playing_id.into_iter().collect()
                }
            }
            _ => playing_id.into_iter().collect(),
        }
    }

    fn add_tracks_to_active_set_with_undo(&mut self, ids: &[i64]) -> (usize, usize) {
        let was_uncreated = self.playlist_state.active_playlist_id.is_none();
        let before = self.playlist_state.draft_track_ids.clone();
        let (added, skipped) =
            self.playlist_state
                .add_tracks_and_persist(&self.db, &self.playlists, ids);
        if added > 0 {
            if let Some(pid) = self.playlist_state.active_playlist_id {
                if was_uncreated {
                    if let Ok(Some(snap)) = self.db.get_playlist_snapshot(pid) {
                        self.engine.send(EngineCommand::RecordUndoEntry(UndoEntry::new(
                            format!(
                                "Create playlist \"{}\" ({added} track(s))",
                                self.playlist_state.active_name
                            ),
                            vec![UndoOp::PlaylistLifecycle {
                                snapshot: snap,
                                existed_before: false,
                            }],
                        )));
                    }
                } else if before != self.playlist_state.draft_track_ids {
                    self.engine.send(EngineCommand::RecordUndoEntry(UndoEntry::new(
                        format!(
                            "Add {added} track(s) -> \"{}\"",
                            self.playlist_state.active_name
                        ),
                        vec![UndoOp::PlaylistItemsChange {
                            playlist_id: pid,
                            before_track_ids: before,
                            after_track_ids: self.playlist_state.draft_track_ids.clone(),
                        }],
                    )));
                }
            }
        }
        (added, skipped)
    }

    fn append_tracks_to_existing_playlist_with_undo(
        &self,
        pl_id: i64,
        pl_name: &str,
        ids: &[i64],
    ) -> Result<(usize, usize), String> {
        let ((added, skipped), entry_opt) = append_tracks_to_playlist_with_undo(
            &self.db,
            pl_id,
            format!("Add {} track(s) -> \"{pl_name}\"", ids.len()),
            ids,
        )?;
        if let Some(entry) = entry_opt {
            self.engine.send(EngineCommand::RecordUndoEntry(entry));
        }
        Ok((added, skipped))
    }

    fn create_playlist_with_tracks_and_undo(
        &self,
        pl_name: &str,
        ids: &[i64],
    ) -> Result<i64, String> {
        let new_id = self
            .db
            .create_playlist(pl_name, ids)
            .map_err(|e| e.to_string())?;
        if let Ok(Some(snap)) = self.db.get_playlist_snapshot(new_id) {
            self.engine.send(EngineCommand::RecordUndoEntry(UndoEntry::new(
                format!("Create playlist \"{pl_name}\""),
                vec![UndoOp::PlaylistLifecycle {
                    snapshot: snap,
                    existed_before: false,
                }],
            )));
        }
        Ok(new_id)
    }

    fn select_playlist_slot(&mut self, slot: usize) {
        let key_num = playlist_slot_key_number(slot);
        let Some(pl) = self.playlists.get(slot).cloned() else {
            let msg = format!(
                "No playlist in slot #{key_num} (only {} playlist(s) saved)",
                self.playlists.len()
            );
            self.playlist_state.status_banner = Some(msg.clone());
            self.last_summary_text = Some(msg);
            return;
        };
        if self.playlist_state.load_playlist(&self.db, &pl) {
            self.refresh_playlists_only();
            let msg = format!("Selected #{key_num} \"{}\" (Target for P)", pl.name);
            self.playlist_state.status_banner = Some(msg.clone());
            self.last_summary_text = Some(msg.clone());
            if self.active_tab == ActiveTab::SonicMap {
                self.sonic_map_state.show_toast(msg);
            }
        }
    }

    fn send_tracks_to_playlist_slot(&mut self, slot: usize, targets: &[i64]) {
        let key_num = playlist_slot_key_number(slot);
        let Some(pl) = self.playlists.get(slot).cloned() else {
            let msg = format!(
                "No playlist in slot #{key_num} (only {} playlist(s) saved)",
                self.playlists.len()
            );
            self.playlist_state.status_banner = Some(msg.clone());
            self.last_summary_text = Some(msg);
            return;
        };
        if targets.is_empty() {
            let msg = format!("No playing or selected track to add to \"{}\"", pl.name);
            self.playlist_state.status_banner = Some(msg.clone());
            self.last_summary_text = Some(msg.clone());
            if self.active_tab == ActiveTab::SonicMap {
                self.sonic_map_state.show_toast(msg);
            }
            return;
        }

        let res = if self.playlist_state.active_playlist_id == Some(pl.id) {
            Ok(self.add_tracks_to_active_set_with_undo(targets))
        } else {
            self.append_tracks_to_existing_playlist_with_undo(pl.id, &pl.name, targets)
        };
        match res {
            Ok((added, skipped)) => {
                let single_name = if targets.len() == 1 {
                    self.db
                        .get_tracks_by_ids(targets)
                        .ok()
                        .and_then(|v| v.into_iter().next())
                        .map(|t| match (&t.artist, &t.title) {
                            (Some(a), Some(title))
                                if !a.trim().is_empty() && !title.trim().is_empty() =>
                            {
                                format!("{} - {}", a.trim(), title.trim())
                            }
                            (_, Some(title)) if !title.trim().is_empty() => {
                                title.trim().to_string()
                            }
                            _ => t.file_name,
                        })
                } else {
                    None
                };
                let msg = match (added, skipped, single_name) {
                    (0, _, Some(name)) => {
                        format!("Already in #{key_num} \"{}\": {name}", pl.name)
                    }
                    (0, _, None) => format!("Track(s) already in #{key_num} \"{}\"", pl.name),
                    (1, 0, Some(name)) => {
                        format!("Added \"{name}\" -> #{key_num} \"{}\"", pl.name)
                    }
                    (a, 0, _) => format!("Added {a} track(s) -> #{key_num} \"{}\"", pl.name),
                    (a, s, _) => format!(
                        "Added {a} track(s) -> #{key_num} \"{}\" ({s} already in set)",
                        pl.name
                    ),
                };
                self.playlist_state.status_banner = Some(msg.clone());
                self.last_summary_text = Some(msg.clone());
                if self.active_tab == ActiveTab::SonicMap {
                    self.sonic_map_state.show_toast(msg);
                }
                self.refresh_playlists_only();
            }
            Err(err) => {
                self.last_error = Some(format!(
                    "Could not add to playlist #{key_num} \"{}\": {err}",
                    pl.name
                ));
            }
        }
    }
}

pub(crate) fn playlist_slot_key_number(slot: usize) -> usize {
    if slot == 9 {
        0
    } else {
        slot + 1
    }
}

pub(crate) fn resolve_selection_or_playing(
    visible_ids: &[i64],
    selection: &MultiSelectState,
    playing_id: Option<i64>,
) -> Vec<i64> {
    if !selection.checked_ids.is_empty() {
        let mut out: Vec<i64> = visible_ids
            .iter()
            .copied()
            .filter(|id| selection.is_checked(*id))
            .collect();
        if out.is_empty() {
            let mut fallback: Vec<i64> = selection.checked_ids.iter().copied().collect();
            fallback.sort_unstable();
            out = fallback;
        }
        out
    } else if !selection.highlighted_ids.is_empty() {
        visible_ids
            .iter()
            .copied()
            .filter(|id| selection.is_highlighted(*id))
            .collect()
    } else if let Some(fid) = selection.focused_id() {
        vec![fid]
    } else {
        playing_id.into_iter().collect()
    }
}

pub(crate) fn playlist_side_panel_bounds(
    avail_w: f32,
    default_w: f32,
    min_main_w: f32,
) -> (f32, f32, f32) {
    let min_w = 240.0_f32;
    let max_by_main = (avail_w - min_main_w).max(min_w);
    let max_w = max_by_main.min((avail_w * 0.65).max(680.0)).max(min_w);
    (min_w.min(max_w), max_w, default_w.min(max_w))
}

pub(crate) fn tab_for_number_key(num: u8, is_in_place: bool) -> Option<ActiveTab> {
    match num {
        1 => Some(ActiveTab::Dashboard),
        2 => Some(ActiveTab::Library),
        3 => Some(ActiveTab::SonicMap),
        4 => {
            if is_in_place {
                None
            } else {
                Some(ActiveTab::ZipCleanup)
            }
        }
        5 => Some(ActiveTab::ReGenre),
        6 => Some(ActiveTab::AiDetector),
        _ => None,
    }
}

pub(crate) fn resolve_settings_return_tab(
    previous: ActiveTab,
    is_in_place: bool,
) -> ActiveTab {
    if previous == ActiveTab::Settings {
        ActiveTab::Dashboard
    } else if is_in_place && previous == ActiveTab::ZipCleanup {
        ActiveTab::Library
    } else {
        previous
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_keys_map_main_tabs_and_skip_zipclean_in_place() {
        assert_eq!(tab_for_number_key(1, false), Some(ActiveTab::Dashboard));
        assert_eq!(tab_for_number_key(2, false), Some(ActiveTab::Library));
        assert_eq!(tab_for_number_key(3, false), Some(ActiveTab::SonicMap));
        assert_eq!(tab_for_number_key(4, false), Some(ActiveTab::ZipCleanup));
        assert_eq!(tab_for_number_key(4, true), None);
        assert_eq!(tab_for_number_key(5, false), Some(ActiveTab::ReGenre));
        assert_eq!(tab_for_number_key(6, false), Some(ActiveTab::AiDetector));
        assert_eq!(tab_for_number_key(7, false), None);
        assert_eq!(tab_for_number_key(0, false), None);
    }

    #[test]
    fn settings_toggle_returns_to_previous_tab_with_safe_fallbacks() {
        for tab in [
            ActiveTab::Dashboard,
            ActiveTab::Library,
            ActiveTab::SonicMap,
            ActiveTab::ReGenre,
            ActiveTab::AiDetector,
        ] {
            assert_eq!(resolve_settings_return_tab(tab, false), tab);
            assert_eq!(resolve_settings_return_tab(tab, true), tab);
        }
        assert_eq!(
            resolve_settings_return_tab(ActiveTab::ZipCleanup, false),
            ActiveTab::ZipCleanup
        );
        assert_eq!(
            resolve_settings_return_tab(ActiveTab::ZipCleanup, true),
            ActiveTab::Library
        );
        assert_eq!(
            resolve_settings_return_tab(ActiveTab::Settings, false),
            ActiveTab::Dashboard
        );
    }

    #[test]
    fn playlist_side_panel_allows_wider_expansion_while_protecting_main_view() {
        let (min_1280, max_1280, def_1280) = playlist_side_panel_bounds(1280.0, 340.0, 380.0);
        assert_eq!(min_1280, 240.0);
        assert_eq!(def_1280, 340.0);
        assert!(max_1280 >= 800.0 && 1280.0 - max_1280 >= 380.0);

        let (_, max_1920, _) = playlist_side_panel_bounds(1920.0, 340.0, 400.0);
        assert!(max_1920 >= 1200.0 && 1920.0 - max_1920 >= 400.0);

        let (min_small, max_small, _) = playlist_side_panel_bounds(600.0, 340.0, 400.0);
        assert_eq!(min_small, 240.0);
        assert_eq!(max_small, 240.0);
    }

    #[test]
    fn quick_playlist_target_resolution_prefers_checked_then_focused_then_playing() {
        let visible = vec![10, 20, 30, 40];
        let mut sel = MultiSelectState::default();
        assert_eq!(
            resolve_selection_or_playing(&visible, &sel, Some(99)),
            vec![99]
        );
        assert!(resolve_selection_or_playing(&visible, &sel, None).is_empty());

        sel.handle_row_click(&visible, 30, false, false);
        assert_eq!(
            resolve_selection_or_playing(&visible, &sel, Some(99)),
            vec![30]
        );

        sel.checked_ids.insert(40);
        sel.checked_ids.insert(10);
        assert_eq!(
            resolve_selection_or_playing(&visible, &sel, Some(99)),
            vec![10, 40]
        );

        assert_eq!(playlist_slot_key_number(0), 1);
        assert_eq!(playlist_slot_key_number(8), 9);
        assert_eq!(playlist_slot_key_number(9), 0);
    }
}
