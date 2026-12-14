#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod theme;
mod views;

use muz_core::{AppConfig, CatalogDb};
use tracing_subscriber::EnvFilter;

use crate::app::MuzJetterApp;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    muz_core::cleanup_old_update_artifacts();

    let mut config = AppConfig::load().unwrap_or_default();
    config.ensure_default_library_profile();
    let db = CatalogDb::open(&config.active_db_path()).expect("Failed to open SQLite catalog");

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!(
            "PREP v{} - DJ Library & Set Preparation",
            env!("CARGO_PKG_VERSION")
        ))
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([920.0, 600.0]);

    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/prep-icon-256.png"))
    {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let res = eframe::run_native(
        "PREP",
        native_options,
        Box::new(move |cc| Ok(Box::new(MuzJetterApp::new(cc, config, db)))),
    );
    if res.is_ok() {
        // Ensure no background audio/filesystem-watcher threads keep the process alive after UI closes.
        std::process::exit(0);
    }
    res
}
