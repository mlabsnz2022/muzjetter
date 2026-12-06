use std::collections::BTreeSet;
use std::path::Path;

use egui::{ProgressBar, RichText, ScrollArea, Ui};
use egui_extras::{Column, TableBuilder};
use muz_core::{
    AppConfig, EngineCommand, EngineHandle, GenreCount, GenreEngine, ReGenreCounts,
    ReGenreDecision, ReGenreProposalRow, ReGenreScope,
};

use crate::audio::{render_inline_scrubber, AudioPlayer};
use crate::theme::{
    card_frame, prominent_search_bar, responsive_split_bar, status_pill, styled_tab_button,
    accent_amber, accent_cyan, accent_emerald, accent_purple, bg_elevated, border_subtle,
    text_muted, text_primary,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReGenreFilter {
    #[default]
    Pending,
    Approved,
    Kept,
    Applied,
    Matched,
}

impl ReGenreFilter {
    pub fn as_db_filter(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Approved => "Approved",
            Self::Kept => "Kept",
            Self::Applied => "Applied",
            Self::Matched => "Matched",
        }
    }
}

pub struct ReGenreViewState {
    pub scope: ReGenreScope,
    pub min_confidence: f32,
    pub force_reanalyze: bool,
    pub filter: ReGenreFilter,
    pub search: String,
    pub focus_search_requested: bool,
    pub override_target_proposal_id: Option<i64>,
    pub override_genre_input: String,
    pub override_just_opened: bool,
}

impl Default for ReGenreViewState {
    fn default() -> Self {
        Self {
            scope: ReGenreScope::AllLibrary,
            min_confidence: 0.30,
            force_reanalyze: false,
            filter: ReGenreFilter::Pending,
            search: String::new(),
            focus_search_requested: false,
            override_target_proposal_id: None,
            override_genre_input: String::new(),
            override_just_opened: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_regene_tab(
    ui: &mut Ui,
    config: &AppConfig,
    model_installed: bool,
    is_busy: bool,
    counts: &ReGenreCounts,
    proposals: &[ReGenreProposalRow],
    library_genres: &[GenreCount],
    state: &mut ReGenreViewState,
    audio: &mut AudioPlayer,
    engine: &EngineHandle,
) -> bool {
    let mut filter_changed = false;
    let in_place = config.is_in_place_mode();

    // 1. Model & Analysis Control Card
    card_frame().show(ui, |ui| {
        let mut download_clicked = false;
        let mut analyze_clicked = false;

        responsive_split_bar(
            ui,
            "regene_header_bar",
            840.0,
            |ui| {
                ui.label(
                    RichText::new("Re-genre Lab")
                        .size(17.0)
                        .strong()
                        .color(text_primary()),
                );
                if in_place {
                    status_pill(ui, "🔒 In-Place: Files stay in place", accent_emerald());
                }
                if model_installed {
                    status_pill(ui, "✓ Discogs-EffNet400 Ready (Local ONNX)", accent_emerald());
                } else {
                    status_pill(ui, "Model Not Downloaded (~18 MB)", accent_amber());
                }
            },
            |ui| {
                if !model_installed {
                    ui.add_enabled_ui(!is_busy, |ui| {
                        if ui
                            .button(
                                RichText::new("⬇ Download Discogs-EffNet Model (~18 MB)")
                                    .strong()
                                    .color(accent_cyan()),
                            )
                            .clicked()
                        {
                            download_clicked = true;
                        }
                    });
                } else {
                    ui.add_enabled_ui(!is_busy, |ui| {
                        if ui
                            .button(
                                RichText::new("▶ Analyze Tracks")
                                    .strong()
                                    .color(accent_emerald()),
                            )
                            .clicked()
                        {
                            analyze_clicked = true;
                        }
                    });
                }
            },
        );

        if download_clicked {
            engine.send(EngineCommand::DownloadReGenreModel);
        }
        if analyze_clicked {
            engine.send(EngineCommand::RunReGenreAnalysis {
                scope: state.scope.clone(),
                min_confidence: state.min_confidence,
                force_reanalyze: state.force_reanalyze,
            });
        }

        ui.add_space(4.0);
        if !model_installed {
            ui.label(
                RichText::new(
                    "Re-genre Lab analyzes your MP3/WAV/FLAC/AIFF/M4A audio locally using Essentia's Discogs-EffNet400 neural classifier (400 music styles, pure Rust, zero cloud uploads). Download the model once to enable audio analysis.",
                )
                .size(12.0)
                .color(text_muted()),
            );
        } else {
            ui.horizontal_wrapped(|ui| {
                let scope_text = match &state.scope {
                    ReGenreScope::AllLibrary => "All Library Tracks".to_string(),
                    ReGenreScope::SortedOnly => if in_place {
                        "Tagged Tracks Only".to_string()
                    } else {
                        "Sorted Tracks Only".to_string()
                    },
                    ReGenreScope::UnknownOnly => if in_place {
                        "Untagged Tracks Only".to_string()
                    } else {
                        "UNKNOWN Folder Only".to_string()
                    },
                    ReGenreScope::Genre(g) => format!("Genre: {g}"),
                    ReGenreScope::TrackIds(ids) => format!("{} Selected Track(s)", ids.len()),
                };
                ui.label(RichText::new("Scope:").color(text_muted()));
                egui::ComboBox::from_id_salt("regene_scope_combo")
                    .selected_text(scope_text)
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.scope,
                            ReGenreScope::AllLibrary,
                            "All Library Tracks",
                        );
                        ui.selectable_value(
                            &mut state.scope,
                            ReGenreScope::SortedOnly,
                            if in_place {
                                "Tagged Tracks Only"
                            } else {
                                "Sorted Tracks Only"
                            },
                        );
                        ui.selectable_value(
                            &mut state.scope,
                            ReGenreScope::UnknownOnly,
                            if in_place {
                                "Untagged Tracks Only"
                            } else {
                                "UNKNOWN Folder Only"
                            },
                        );
                        for g in library_genres {
                            ui.selectable_value(
                                &mut state.scope,
                                ReGenreScope::Genre(g.genre.clone()),
                                format!("Genre: {} ({})", g.genre, g.count),
                            );
                        }
                    });

                ui.separator();

                ui.label(RichText::new("Min confidence:").color(text_muted()));
                let mut pct = (state.min_confidence * 100.0).round();
                if ui
                    .add(egui::Slider::new(&mut pct, 10.0..=95.0).suffix("%"))
                    .changed()
                {
                    state.min_confidence = (pct / 100.0).clamp(0.05, 0.99);
                }

                ui.separator();

                ui.checkbox(&mut state.force_reanalyze, "Re-analyze already checked")
                    .on_hover_text("Include tracks that were already analyzed in earlier passes");
            });
        }
    });

    ui.add_space(6.0);

    // 2. Review Filter Tabs & Bulk Action Bar
    card_frame().show(ui, |ui| {
        let mut apply_clicked = false;
        let mut keep_all_clicked = false;
        let mut approve_all_clicked = false;
        let mut approve_50_clicked = false;
        let is_pending_tab = state.filter == ReGenreFilter::Pending;

        responsive_split_bar(
            ui,
            "regene_filter_bar",
            940.0,
            |ui| {
                for (label, f) in [
                    (format!("Pending ({})", counts.pending), ReGenreFilter::Pending),
                    (format!("Approved ({})", counts.approved), ReGenreFilter::Approved),
                    (format!("Kept ({})", counts.kept), ReGenreFilter::Kept),
                    (format!("Applied ({})", counts.applied), ReGenreFilter::Applied),
                    (format!("Matched ({})", counts.matched), ReGenreFilter::Matched),
                ] {
                    if styled_tab_button(ui, state.filter == f, &label, text_primary()).clicked() {
                        state.filter = f;
                        filter_changed = true;
                    }
                }
            },
            |ui| {
                if is_pending_tab && counts.pending > 0 {
                    if ui.small_button("Approve ≥ 50%").clicked() {
                        approve_50_clicked = true;
                    }
                    if ui.small_button("Approve All Pending").clicked() {
                        approve_all_clicked = true;
                    }
                    if ui.small_button("Keep All Pending").clicked() {
                        keep_all_clicked = true;
                    }
                }

                ui.add_enabled_ui(
                    counts.approved > 0 && (in_place || config.output_dir.is_some()),
                    |ui| {
                        let apply_lbl = if in_place {
                            format!("✓ Write Approved Tags In-Place ({})", counts.approved)
                        } else {
                            format!("✓ Apply Approved Changes ({})", counts.approved)
                        };
                        let apply_tip = if in_place {
                            "Writes approved genre tags directly into your audio files without moving or renaming any files"
                        } else {
                            "Rewrites embedded audio genre tags and moves approved tracks to their new genre folders"
                        };
                        if ui
                            .button(RichText::new(apply_lbl).strong().color(accent_emerald()))
                            .on_hover_text(apply_tip)
                            .clicked()
                        {
                            apply_clicked = true;
                        }
                    },
                );
            },
        );

        if keep_all_clicked {
            engine.send(EngineCommand::BulkSetReGenreDecision {
                min_confidence: None,
                decision: ReGenreDecision::KeptOriginal,
            });
        }
        if approve_all_clicked {
            engine.send(EngineCommand::BulkSetReGenreDecision {
                min_confidence: None,
                decision: ReGenreDecision::Approved,
            });
        }
        if approve_50_clicked {
            engine.send(EngineCommand::BulkSetReGenreDecision {
                min_confidence: Some(0.50),
                decision: ReGenreDecision::Approved,
            });
        }
        if apply_clicked {
            // Stop playback in case any approved file is currently open by AudioPlayer
            audio.stop();
            engine.send(EngineCommand::ApplyApprovedReGenre);
        }

        ui.add_space(5.0);
        prominent_search_bar(
            ui,
            "regene_search",
            &mut state.search,
            "Search proposals by track, artist, title or genre… (F3)",
            &mut state.focus_search_requested,
            240.0,
            380.0,
        );
    });

    ui.add_space(6.0);

    let search_needle = state.search.trim().to_ascii_lowercase();
    let filtered_proposals: Vec<&ReGenreProposalRow> = proposals
        .iter()
        .filter(|p| {
            if search_needle.is_empty() {
                return true;
            }
            p.file_name.to_ascii_lowercase().contains(&search_needle)
                || p.artist
                    .as_deref()
                    .is_some_and(|a| a.to_ascii_lowercase().contains(&search_needle))
                || p.title
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(&search_needle))
                || p.current_genre.to_ascii_lowercase().contains(&search_needle)
                || p.proposed_genre.to_ascii_lowercase().contains(&search_needle)
                || p.runner_ups
                    .iter()
                    .any(|r| r.genre.to_ascii_lowercase().contains(&search_needle))
        })
        .collect();

    // 3. Proposal Review Table
    if filtered_proposals.is_empty() {
        card_frame().show(ui, |ui| {
            let msg = if !proposals.is_empty() && !search_needle.is_empty() {
                "No Re-genre proposals match your search.".to_string()
            } else {
                match state.filter {
                    ReGenreFilter::Pending => {
                        if model_installed {
                            "No pending genre mismatch proposals. Click 'Analyze Tracks' to scan your library."
                        } else {
                            "Download the Discogs-EffNet400 model above to analyze your tracks."
                        }
                    }
                    ReGenreFilter::Approved => {
                        "No approved proposals queued. Approve or override pending proposals, then click 'Apply Approved Changes'."
                    }
                    ReGenreFilter::Kept => "No proposals marked as Kept Original.",
                    ReGenreFilter::Applied => "No Re-genre changes have been applied yet.",
                    ReGenreFilter::Matched => "No tracks confirmed matching yet.",
                }
                .to_string()
            };
            ui.label(RichText::new(msg).color(text_muted()));
        });
        return filter_changed;
    }

    card_frame().show(ui, |ui| {
        ScrollArea::horizontal()
            .id_salt("regene_table_hscroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::remainder().at_least(340.0))
                    .column(Column::initial(110.0).at_least(80.0))
                    .column(Column::initial(190.0).at_least(140.0))
                    .column(Column::initial(105.0).at_least(85.0))
                    .column(Column::initial(185.0).at_least(165.0))
                    .header(24.0, |mut header| {
                        header.col(|ui| {
                            ui.strong("Track (click to play / stop)");
                        });
                        header.col(|ui| {
                            ui.strong("Current Genre");
                        });
                        header.col(|ui| {
                            ui.strong("Proposed Genre & Runner-ups");
                        });
                        header.col(|ui| {
                            ui.strong("Confidence");
                        });
                        header.col(|ui| {
                            ui.strong("Decision");
                        });
                    })
                    .body(|body| {
                        body.rows(30.0, filtered_proposals.len(), |mut row| {
                            let p = filtered_proposals[row.index()];
                            let is_playing_row = audio.current_track_id() == Some(p.track_id);

                    row.col(|ui| {
                        let label = match (&p.artist, &p.title) {
                            (Some(a), Some(title)) => format!("{a} - {title}"),
                            _ => p.file_name.clone(),
                        };

                        ui.horizontal(|ui| {
                            let track_text = if is_playing_row {
                                RichText::new(format!("🔊 {label}"))
                                    .strong()
                                    .color(accent_emerald())
                            } else {
                                RichText::new(&label).color(text_primary())
                            };

                            let resp = ui
                                .add(egui::Label::new(track_text).sense(egui::Sense::click()))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if is_playing_row {
                                    format!("Click to stop • {}", p.file_path)
                                } else {
                                    format!("Click to play • {}", p.file_path)
                                });

                            if resp.clicked() {
                                audio.toggle_track(
                                    p.track_id,
                                    Path::new(&p.file_path),
                                    p.duration_secs,
                                );
                            }

                            if is_playing_row {
                                render_inline_scrubber(ui, ("regene_scrub", p.id), 160.0, audio);
                            }
                        });
                    });

                    row.col(|ui| {
                        let color = if p.current_genre == "UNKNOWN" {
                            accent_amber()
                        } else {
                            text_muted()
                        };
                        ui.label(RichText::new(&p.current_genre).color(color));
                    });

                    row.col(|ui| {
                        let target_label = match &p.decision {
                            ReGenreDecision::Overridden(custom) => format!("{custom} (custom)"),
                            _ => p.proposed_genre.clone(),
                        };
                        let runner_text = if p.runner_ups.is_empty() {
                            String::new()
                        } else {
                            let subs: Vec<String> = p
                                .runner_ups
                                .iter()
                                .take(2)
                                .map(|r| format!("{} {:.0}%", r.genre, r.confidence * 100.0))
                                .collect();
                            format!("Also: {}", subs.join(", "))
                        };
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(target_label)
                                    .strong()
                                    .color(accent_purple()),
                            );
                            if !runner_text.is_empty() {
                                ui.label(RichText::new(runner_text).size(10.5).color(text_muted()));
                            }
                        });
                    });

                    row.col(|ui| {
                        let conf_color = if p.confidence >= 0.65 {
                            accent_emerald()
                        } else if p.confidence >= 0.40 {
                            accent_cyan()
                        } else {
                            accent_amber()
                        };
                        ui.add(
                            ProgressBar::new(p.confidence.clamp(0.0, 1.0))
                                .fill(conf_color)
                                .text(format!("{:.0}%", p.confidence * 100.0))
                                .desired_width(90.0)
                                .desired_height(15.0),
                        );
                    });

                    row.col(|ui| {
                        match &p.decision {
                            ReGenreDecision::Applied => {
                                status_pill(ui, "Applied", accent_emerald());
                            }
                            ReGenreDecision::Matched => {
                                status_pill(ui, "Matched", accent_cyan());
                            }
                            _ => {
                                let is_approved = matches!(
                                    p.decision,
                                    ReGenreDecision::Approved | ReGenreDecision::Overridden(_)
                                );
                                if !is_approved
                                    && ui
                                        .small_button(RichText::new("Approve").color(accent_emerald()))
                                        .clicked()
                                {
                                    engine.send(EngineCommand::SetReGenreDecision {
                                        proposal_id: p.id,
                                        decision: ReGenreDecision::Approved,
                                    });
                                }
                                if ui
                                    .small_button(RichText::new("Override…").color(accent_cyan()))
                                    .clicked()
                                {
                                    state.override_target_proposal_id = Some(p.id);
                                    state.override_just_opened = true;
                                    state.override_genre_input = match &p.decision {
                                        ReGenreDecision::Overridden(c) => c.clone(),
                                        _ => p.proposed_genre.clone(),
                                    };
                                }
                                if p.decision != ReGenreDecision::KeptOriginal
                                    && ui.small_button("Keep").clicked()
                                {
                                    engine.send(EngineCommand::SetReGenreDecision {
                                        proposal_id: p.id,
                                        decision: ReGenreDecision::KeptOriginal,
                                    });
                                }
                            }
                        }
                    });
                        });
                    });
            });
    });

    // Override Genre Modal with live type-to-autocomplete dropdown
    if let Some(proposal_id) = state.override_target_proposal_id {
        let genre_engine = GenreEngine::new(&config.genre_aliases);
        let mut all_genres: BTreeSet<String> = genre_engine.known_genres().into_iter().collect();
        for g in library_genres {
            if !g.genre.is_empty() && g.genre != "UNKNOWN" && g.genre != "DUPES" {
                all_genres.insert(g.genre.clone());
            }
        }

        let needle = state.override_genre_input.trim().to_lowercase();
        let mut filtered: Vec<String> = all_genres
            .into_iter()
            .filter(|g| needle.is_empty() || g.to_lowercase().contains(&needle))
            .collect();
        filtered.sort_by(|a, b| {
            let a_prefix = !needle.is_empty() && a.to_lowercase().starts_with(&needle);
            let b_prefix = !needle.is_empty() && b.to_lowercase().starts_with(&needle);
            b_prefix
                .cmp(&a_prefix)
                .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
        });

        egui::Window::new("Override Proposed Genre")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ui.ctx(), |ui| {
                ui.set_min_width(280.0);
                ui.label(if in_place {
                    "Enter or pick the correct genre tag:"
                } else {
                    "Enter or pick the correct genre folder:"
                });

                let input_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.override_genre_input)
                        .hint_text("Type to search genres…")
                        .desired_width(280.0),
                );
                if state.override_just_opened {
                    input_resp.request_focus();
                    state.override_just_opened = false;
                }

                let submitted_enter = input_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !state.override_genre_input.trim().is_empty();

                egui::Frame::none()
                    .fill(bg_elevated())
                    .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::same(6.0))
                    .show(ui, |ui| {
                        ui.set_min_width(268.0);
                        if filtered.is_empty() {
                            let hint_msg = if in_place {
                                format!(
                                    "Will write new genre tag '{}'",
                                    state.override_genre_input.trim()
                                )
                            } else {
                                format!(
                                    "Will create new genre folder '{}'",
                                    state.override_genre_input.trim()
                                )
                            };
                            ui.label(
                                RichText::new(hint_msg)
                                    .size(11.5)
                                    .color(accent_amber()),
                            );
                        } else {
                            ScrollArea::vertical()
                                .id_salt("regene_override_autocomplete_scroll")
                                .max_height(150.0)
                                .show(ui, |ui| {
                                    for g in &filtered {
                                        let is_exact = state
                                            .override_genre_input
                                            .trim()
                                            .eq_ignore_ascii_case(g);
                                        if ui
                                            .selectable_label(is_exact, RichText::new(g).size(12.5))
                                            .clicked()
                                        {
                                            state.override_genre_input = g.clone();
                                        }
                                    }
                                });
                        }
                    });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let can_apply = !state.override_genre_input.trim().is_empty();
                    let clicked = ui
                        .add_enabled(can_apply, egui::Button::new("Save Override"))
                        .clicked();
                    if can_apply && (clicked || submitted_enter) {
                        engine.send(EngineCommand::SetReGenreDecision {
                            proposal_id,
                            decision: ReGenreDecision::Overridden(
                                state.override_genre_input.trim().to_string(),
                            ),
                        });
                        state.override_target_proposal_id = None;
                    }
                    if ui.button("Cancel").clicked() {
                        state.override_target_proposal_id = None;
                    }
                });
            });
    }

    filter_changed
}
