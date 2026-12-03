use egui::{RichText, Ui};
use muz_core::DashboardStats;

use crate::theme::{card_frame, status_pill, ACCENT_CYAN, ACCENT_PURPLE, TEXT_MUTED, TEXT_PRIMARY};

pub fn render_regene_tab(ui: &mut Ui, stats: &DashboardStats) {
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Re-genre Lab")
                    .size(18.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            status_pill(ui, "Phase 2 Roadmap • Ready for Integration", ACCENT_PURPLE);
        });
        ui.add_space(8.0);
        ui.label(
            "Planned audio-content genre verification & correction system:",
        );
        ui.add_space(6.0);

        for bullet in [
            "1. Local Audio Decoding & Multi-Slice Sampling (symphonia): samples 25% / 50% / 75% of each track to avoid DJ intro/outro percussion bias.",
            "2. Local AI Genre Classification (ONNX Runtime + DirectML GPU / CPU fallback): uses Discogs-EffNet400 to classify 400 fine-grained electronic & mainstream subgenres.",
            "3. Mismatch Detection: compares predicted audio genre against the file's ID3 / RIFF INFO tag.",
            "4. Human-in-the-Loop Review Queue: listen with a built-in preview player, inspect confidence & runner-up genres, and Approve / Override / Keep each proposal before any tag is rewritten or file moved.",
        ] {
            ui.label(RichText::new(bullet).color(TEXT_MUTED));
        }

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Catalog Readiness:").strong());
            status_pill(
                ui,
                &format!("{} tracks indexed in SQLite", stats.total_tracks),
                ACCENT_CYAN,
            );
        });
        ui.label(
            RichText::new(
                "The SQLite `regene_proposals` table and `muz_core::GenreAnalyzer` trait are already wired into the codebase.",
            )
            .size(12.0)
            .color(TEXT_MUTED),
        );
    });
}
