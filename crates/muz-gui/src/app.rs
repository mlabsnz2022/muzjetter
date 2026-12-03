use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Color32, ProgressBar, RichText, Ui};
use muz_core::{
    ActivityRecord, AppConfig, CatalogDb, DashboardStats, DiskHealth, DiskStatus, EngineCommand,
    EngineEvent, EngineHandle, GenreCount, PendingZipRecord, TaskProgress, TrackRecord,
};

use crate::theme::{
    apply_studio_theme, card_frame, status_pill, ACCENT_AMBER, ACCENT_CYAN, ACCENT_EMERALD,
    ACCENT_PURPLE, ACCENT_RED, BG_SURFACE, TEXT_MUTED, TEXT_PRIMARY,
};
use crate::views::dashboard::{open_in_explorer, render_dashboard, DashboardAction};
use crate::views::library::{render_library, LibraryViewState};
use crate::views::regene_tab::render_regene_tab;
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
}

pub struct MuzJetterApp {
    config: AppConfig,
    db: CatalogDb,
    engine: EngineHandle,
    active_tab: ActiveTab,

    // Live engine telemetry
    is_scanning: bool,
    tasks: BTreeMap<u8, TaskProgress>,
    seconds_until_scan: u64,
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
    activity: Vec<ActivityRecord>,
    tracks: Vec<TrackRecord>,

    // View states
    activity_filter: String,
    zip_state: ZipCleanupState,
    library_state: LibraryViewState,
    settings_state: SettingsViewState,
    theme_applied: bool,
}

impl MuzJetterApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: AppConfig, db: CatalogDb) -> Self {
        let ctx = cc.egui_ctx.clone();
        let engine = EngineHandle::spawn(config.clone(), db.clone(), move || {
            ctx.request_repaint();
        });

        let mut app = Self {
            seconds_until_scan: config.scan_interval_secs,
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
            activity: Vec::new(),
            tracks: Vec::new(),
            activity_filter: String::new(),
            zip_state: ZipCleanupState::default(),
            library_state: LibraryViewState::default(),
            settings_state: SettingsViewState::default(),
            theme_applied: false,
        };
        app.refresh_catalog_views();
        app
    }

    fn refresh_catalog_views(&mut self) {
        self.stats = self.db.dashboard_stats().unwrap_or_default();
        self.genres = self.db.genre_counts().unwrap_or_default();
        self.pending_zips = self.db.list_pending_zips().unwrap_or_default();
        self.activity = self.db.list_activity(150).unwrap_or_default();
        self.refresh_tracks_only();
    }

    fn refresh_tracks_only(&mut self) {
        self.tracks = self
            .db
            .list_tracks(
                self.library_state.filter,
                &self.library_state.search,
                self.library_state.genre_filter.as_deref(),
                500,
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
                    seconds_remaining,
                    auto_scan_enabled: _,
                } => {
                    self.seconds_until_scan = seconds_remaining;
                }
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
                        "LOW DISK SPACE on {drive}: {available_gb:.2} GB free (critical threshold {critical_gb:.2} GB) — processing paused!"
                    ));
                }
                EngineEvent::ZipReadyForCleanup { .. } => {
                    need_refresh = true;
                }
                EngineEvent::ScanFinished(summary) => {
                    self.is_scanning = false;
                    self.tasks.clear();
                    let prefix = if summary.dry_run { "[Dry Run] " } else { "" };
                    self.last_summary_text = Some(format!(
                        "{prefix}Sorted: {} • Unknown: {} • Dupes: {} • ZIPs: {}",
                        summary.sorted_count,
                        summary.unknown_count,
                        summary.dupe_count,
                        summary.zips_extracted
                    ));
                    if let Some(first_err) = summary.errors.first() {
                        self.last_error = Some(first_err.clone());
                    }
                    need_refresh = true;
                }
                EngineEvent::CatalogChanged => {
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
                    RichText::new("MuzJetter2")
                        .size(18.0)
                        .strong()
                        .color(ACCENT_CYAN),
                );

                ui.separator();

                let can_scan =
                    self.config.watch_dir.is_some() && self.config.output_dir.is_some() && !self.is_scanning;

                ui.add_enabled_ui(can_scan, |ui| {
                    if ui
                        .button(RichText::new("▶ Scan Now").strong().color(ACCENT_EMERALD))
                        .clicked()
                    {
                        self.engine.send(EngineCommand::ScanNow {
                            dry_run_override: None,
                        });
                    }
                });

                if ui
                    .checkbox(&mut self.config.dry_run, "Dry Run")
                    .on_hover_text("Preview what would happen without moving or extracting any files")
                    .changed()
                {
                    config_changed = true;
                }

                ui.separator();

                if ui
                    .checkbox(&mut self.config.auto_scan_enabled, "Auto-Scan")
                    .changed()
                {
                    config_changed = true;
                }

                egui::ComboBox::from_id_salt("scan_interval_combo")
                    .selected_text(format_interval(self.config.scan_interval_secs))
                    .width(86.0)
                    .show_ui(ui, |ui| {
                        for (secs, label) in [
                            (60, "1 min"),
                            (120, "2 min"),
                            (300, "5 min"),
                            (600, "10 min"),
                            (900, "15 min"),
                            (1800, "30 min"),
                        ] {
                            if ui
                                .selectable_value(&mut self.config.scan_interval_secs, secs, label)
                                .changed()
                            {
                                config_changed = true;
                            }
                        }
                    });

                if self.config.auto_scan_enabled
                    && self.config.watch_dir.is_some()
                    && self.config.output_dir.is_some()
                {
                    let mins = self.seconds_until_scan / 60;
                    let secs = self.seconds_until_scan % 60;
                    status_pill(
                        ui,
                        &format!("Next scan in {mins:02}:{secs:02}"),
                        ACCENT_CYAN,
                    );
                }

                if let Some(ref txt) = self.last_summary_text {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(txt).size(12.0).color(TEXT_MUTED));
                    });
                }
            });

            ui.add_space(6.0);

            // Row 2: Folder Pickers
            ui.columns(2, |cols| {
                config_changed |= folder_picker_row(
                    &mut cols[0],
                    "Watch Folder (Downloads):",
                    &mut self.config.watch_dir,
                );
                config_changed |= folder_picker_row(
                    &mut cols[1],
                    "Output Folder (Sorted Library):",
                    &mut self.config.output_dir,
                );
            });
        });

        if config_changed {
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

                // 3. Pending ZIP Cleanup Alert Pill
                if !self.pending_zips.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(
                                RichText::new(format!(
                                    "📦 {} ZIP(s) verified — Review & Delete",
                                    self.pending_zips.len()
                                ))
                                .strong()
                                .color(ACCENT_AMBER),
                            )
                            .clicked()
                        {
                            self.active_tab = ActiveTab::ZipCleanup;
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

                    let zip_label = if self.pending_zips.is_empty() {
                        "ZIP Cleanup".to_string()
                    } else {
                        format!("ZIP Cleanup ({})", self.pending_zips.len())
                    };
                    tab_btn(ui, &mut self.active_tab, ActiveTab::ZipCleanup, &zip_label);

                    let lib_label = if self.stats.unknown_tracks > 0 {
                        format!("Library & Unknowns ({})", self.stats.unknown_tracks)
                    } else {
                        "Library & Unknowns".to_string()
                    };
                    tab_btn(ui, &mut self.active_tab, ActiveTab::Library, &lib_label);

                    tab_btn(ui, &mut self.active_tab, ActiveTab::Settings, "Settings & Genres");
                    tab_btn(
                        ui,
                        &mut self.active_tab,
                        ActiveTab::ReGenre,
                        "Re-genre Lab (Phase 2)",
                    );
                });
            });
        ui.add_space(8.0);
    }
}

impl eframe::App for MuzJetterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.theme_applied {
            apply_studio_theme(ctx);
            self.theme_applied = true;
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
                        &self.activity,
                        &mut self.activity_filter,
                        &self.engine,
                    );
                    match action {
                        DashboardAction::None => {}
                        DashboardAction::OpenGenreInLibrary(genre) => {
                            self.library_state.filter = muz_core::TrackFilter::Sorted;
                            self.library_state.genre_filter = Some(genre);
                            self.refresh_tracks_only();
                            self.active_tab = ActiveTab::Library;
                        }
                        DashboardAction::OpenLibraryFilter(f) => {
                            self.library_state.filter = f;
                            self.library_state.genre_filter = None;
                            self.refresh_tracks_only();
                            self.active_tab = ActiveTab::Library;
                        }
                        DashboardAction::OpenZipCleanup => {
                            self.active_tab = ActiveTab::ZipCleanup;
                        }
                    }
                }
                ActiveTab::ZipCleanup => {
                    render_zip_cleanup(
                        ui,
                        &self.config,
                        &self.pending_zips,
                        &mut self.zip_state,
                        &self.engine,
                    );
                }
                ActiveTab::Library => {
                    if render_library(
                        ui,
                        &self.config,
                        &self.tracks,
                        &mut self.library_state,
                        &self.engine,
                    ) {
                        self.refresh_tracks_only();
                    }
                }
                ActiveTab::Settings => {
                    render_settings(ui, &mut self.config, &mut self.settings_state, &self.engine);
                }
                ActiveTab::ReGenre => {
                    render_regene_tab(ui, &self.stats);
                }
            }
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.engine.send(EngineCommand::Shutdown);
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
    let text = if selected {
        RichText::new(label).strong().color(ACCENT_CYAN)
    } else if target == ActiveTab::ReGenre {
        RichText::new(label).color(ACCENT_PURPLE)
    } else {
        RichText::new(label).color(TEXT_PRIMARY)
    };
    if ui.selectable_label(selected, text).clicked() {
        *current = target;
    }
}

fn format_interval(secs: u64) -> String {
    if secs.is_multiple_of(60) {
        format!("{} min", secs / 60)
    } else {
        format!("{secs} sec")
    }
}
