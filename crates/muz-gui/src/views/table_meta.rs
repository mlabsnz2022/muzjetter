use std::cmp::Ordering;
use std::path::Path;

use egui::{RichText, Ui};
use muz_core::{
    AiDetectionRow, AiVerdict, LibraryColumn, ReGenreProposalRow, TrackRecord, TrackStatus,
};

use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_purple, accent_red, format_bytes,
    status_pill, text_muted, text_primary, TableColumnSpec,
};

/// Shared metadata column subset corresponding to all Library metadata columns
/// beyond the panel's primary Track / Genre / Actions columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackMetaColumn {
    Bpm,
    Key,
    Duration,
    Format,
    Album,
    Comment,
    Folder,
    Source,
    Size,
    DateAdded,
    Status,
}

impl TrackMetaColumn {
    pub const ALL: &'static [TrackMetaColumn] = &[
        Self::Bpm,
        Self::Key,
        Self::Duration,
        Self::Format,
        Self::Album,
        Self::Comment,
        Self::Folder,
        Self::Source,
        Self::Size,
        Self::DateAdded,
        Self::Status,
    ];

    pub fn from_library_column(col: LibraryColumn) -> Option<Self> {
        match col {
            LibraryColumn::Bpm => Some(Self::Bpm),
            LibraryColumn::Key => Some(Self::Key),
            LibraryColumn::Duration => Some(Self::Duration),
            LibraryColumn::Format => Some(Self::Format),
            LibraryColumn::Album => Some(Self::Album),
            LibraryColumn::Comment => Some(Self::Comment),
            LibraryColumn::Folder => Some(Self::Folder),
            LibraryColumn::Source => Some(Self::Source),
            LibraryColumn::Size => Some(Self::Size),
            LibraryColumn::DateAdded => Some(Self::DateAdded),
            LibraryColumn::Status => Some(Self::Status),
            LibraryColumn::Genre | LibraryColumn::Actions => None,
        }
    }

    pub fn to_library_column(self) -> LibraryColumn {
        match self {
            Self::Bpm => LibraryColumn::Bpm,
            Self::Key => LibraryColumn::Key,
            Self::Duration => LibraryColumn::Duration,
            Self::Format => LibraryColumn::Format,
            Self::Album => LibraryColumn::Album,
            Self::Comment => LibraryColumn::Comment,
            Self::Folder => LibraryColumn::Folder,
            Self::Source => LibraryColumn::Source,
            Self::Size => LibraryColumn::Size,
            Self::DateAdded => LibraryColumn::DateAdded,
            Self::Status => LibraryColumn::Status,
        }
    }

    pub fn label(self) -> &'static str {
        self.to_library_column().label()
    }

    pub fn default_asc(self) -> bool {
        match self {
            Self::Bpm
            | Self::Key
            | Self::Duration
            | Self::Format
            | Self::Album
            | Self::Comment
            | Self::Folder
            | Self::Source
            | Self::Status => true,
            Self::Size | Self::DateAdded => false,
        }
    }

    pub fn column_spec(self) -> TableColumnSpec {
        let (default_w, min_w, flex) = match self {
            Self::Bpm => (64.0, 50.0, 0.35),
            Self::Key => (64.0, 48.0, 0.35),
            Self::Duration => (68.0, 54.0, 0.35),
            Self::Format => (60.0, 48.0, 0.30),
            Self::Album => (135.0, 80.0, 1.2),
            Self::Comment => (160.0, 85.0, 1.4),
            Self::Folder => (140.0, 85.0, 1.2),
            Self::Source => (84.0, 62.0, 0.5),
            Self::Size => (82.0, 62.0, 0.45),
            Self::DateAdded => (96.0, 72.0, 0.5),
            Self::Status => (90.0, 68.0, 0.6),
        };
        TableColumnSpec {
            fixed: false,
            default_w,
            min_w,
            flex,
        }
    }
}

/// Borrowed view over any catalog row (Library track, Re-genre row, AI detection row).
pub struct TrackMetaView<'a> {
    pub file_path: &'a str,
    pub extension: &'a str,
    pub album: Option<&'a str>,
    pub bpm: Option<f64>,
    pub duration_secs: Option<f64>,
    pub comment: Option<&'a str>,
    pub musical_key: Option<&'a str>,
    pub file_size: u64,
    pub genre_source: &'a str,
    pub status: TrackStatus,
    pub processed_at: &'a str,
}

impl<'a> TrackMetaView<'a> {
    pub fn from_track(t: &'a TrackRecord) -> Self {
        Self {
            file_path: &t.file_path,
            extension: &t.extension,
            album: t.album.as_deref(),
            bpm: t.bpm,
            duration_secs: t.duration_secs,
            comment: t.comment.as_deref(),
            musical_key: t.musical_key.as_deref(),
            file_size: t.file_size,
            genre_source: &t.genre_source,
            status: t.status,
            processed_at: &t.processed_at,
        }
    }

    pub fn from_regene(p: &'a ReGenreProposalRow) -> Self {
        Self {
            file_path: &p.file_path,
            extension: &p.extension,
            album: p.album.as_deref(),
            bpm: p.bpm,
            duration_secs: p.duration_secs,
            comment: p.comment.as_deref(),
            musical_key: p.musical_key.as_deref(),
            file_size: p.file_size,
            genre_source: &p.genre_source,
            status: p.status,
            processed_at: &p.processed_at,
        }
    }

    pub fn from_ai(r: &'a AiDetectionRow) -> Self {
        Self {
            file_path: &r.file_path,
            extension: &r.extension,
            album: r.album.as_deref(),
            bpm: r.bpm,
            duration_secs: r.duration_secs,
            comment: r.comment.as_deref(),
            musical_key: r.musical_key.as_deref(),
            file_size: r.file_size,
            genre_source: &r.genre_source,
            status: r.status,
            processed_at: &r.processed_at,
        }
    }
}

pub fn cmp_ci(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

pub fn compare_opt_f64_missing_last(a: Option<f64>, b: Option<f64>, asc: bool) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => {
            if asc {
                x.total_cmp(&y)
            } else {
                y.total_cmp(&x)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

pub fn compare_opt_str_missing_last(a: Option<&str>, b: Option<&str>, asc: bool) -> Ordering {
    let a_clean = a.map(str::trim).filter(|s| !s.is_empty());
    let b_clean = b.map(str::trim).filter(|s| !s.is_empty());
    match (a_clean, b_clean) {
        (Some(x), Some(y)) => {
            let o = cmp_ci(x, y);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

pub fn status_rank(status: TrackStatus) -> u8 {
    match status {
        TrackStatus::Sorted => 0,
        TrackStatus::Unknown => 1,
        TrackStatus::Dupe => 2,
    }
}

pub fn folder_name_from_path(file_path: &str) -> &str {
    Path::new(file_path)
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("-")
}

pub fn format_bpm(bpm: Option<f64>) -> String {
    match bpm {
        None => "-".to_string(),
        Some(v) => {
            if (v - v.round()).abs() < 0.05 {
                format!("{:.0}", v.round())
            } else {
                format!("{:.1}", v)
            }
        }
    }
}

pub fn format_duration_col(secs: Option<f64>) -> String {
    match secs {
        None => "-".to_string(),
        Some(s) => format_duration_hms(s),
    }
}

pub fn format_duration_hms(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_date_added(rfc3339: &str) -> &str {
    if rfc3339.len() >= 10 && rfc3339.is_char_boundary(10) {
        &rfc3339[..10]
    } else if rfc3339.is_empty() {
        "-"
    } else {
        rfc3339
    }
}

pub fn compare_meta_column(
    a: &TrackMetaView<'_>,
    b: &TrackMetaView<'_>,
    col: TrackMetaColumn,
    asc: bool,
) -> Ordering {
    match col {
        TrackMetaColumn::Bpm => compare_opt_f64_missing_last(a.bpm, b.bpm, asc),
        TrackMetaColumn::Key => compare_opt_str_missing_last(a.musical_key, b.musical_key, asc),
        TrackMetaColumn::Duration => {
            compare_opt_f64_missing_last(a.duration_secs, b.duration_secs, asc)
        }
        TrackMetaColumn::Format => {
            let o = cmp_ci(a.extension, b.extension);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        TrackMetaColumn::Album => compare_opt_str_missing_last(a.album, b.album, asc),
        TrackMetaColumn::Comment => compare_opt_str_missing_last(a.comment, b.comment, asc),
        TrackMetaColumn::Folder => {
            let fa = folder_name_from_path(a.file_path);
            let fb = folder_name_from_path(b.file_path);
            compare_opt_str_missing_last(
                (fa != "-").then_some(fa),
                (fb != "-").then_some(fb),
                asc,
            )
        }
        TrackMetaColumn::Source => {
            let o = cmp_ci(a.genre_source, b.genre_source);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        TrackMetaColumn::Size => {
            let o = a.file_size.cmp(&b.file_size);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        TrackMetaColumn::DateAdded => {
            let o = a.processed_at.cmp(b.processed_at);
            if asc {
                o
            } else {
                o.reverse()
            }
        }
        TrackMetaColumn::Status => {
            let o = status_rank(a.status).cmp(&status_rank(b.status));
            if asc {
                o
            } else {
                o.reverse()
            }
        }
    }
}

pub fn render_meta_cell(
    ui: &mut Ui,
    meta: &TrackMetaView<'_>,
    col: TrackMetaColumn,
    in_place: bool,
    ai_badge: Option<(AiVerdict, f32)>,
    row_font: f32,
    sub_font: f32,
) {
    match col {
        TrackMetaColumn::Bpm => {
            let txt = format_bpm(meta.bpm);
            let color = if meta.bpm.is_some() {
                text_primary()
            } else {
                text_muted()
            };
            ui.label(RichText::new(txt).size(row_font).monospace().color(color));
        }
        TrackMetaColumn::Key => {
            let key_text = meta.musical_key.map(str::trim).filter(|s| !s.is_empty());
            let (label, color) = match key_text {
                Some(k) => (k, accent_cyan()),
                None => ("-", text_muted()),
            };
            ui.label(RichText::new(label).monospace().size(sub_font).color(color));
        }
        TrackMetaColumn::Duration => {
            let txt = format_duration_col(meta.duration_secs);
            let color = if meta.duration_secs.is_some() {
                text_primary()
            } else {
                text_muted()
            };
            ui.label(RichText::new(txt).size(row_font).monospace().color(color));
        }
        TrackMetaColumn::Format => {
            let ext_upper = meta.extension.to_uppercase();
            let is_lossless = matches!(
                meta.extension.to_ascii_lowercase().as_str(),
                "wav" | "flac" | "aiff" | "aif"
            );
            let color = if is_lossless {
                accent_cyan()
            } else {
                text_muted()
            };
            ui.label(
                RichText::new(ext_upper)
                    .monospace()
                    .size(sub_font)
                    .color(color),
            );
        }
        TrackMetaColumn::Album => {
            let album_text = meta.album.map(str::trim).filter(|s| !s.is_empty());
            let (label, color) = match album_text {
                Some(a) => (a, text_primary()),
                None => ("-", text_muted()),
            };
            ui.label(RichText::new(label).size(sub_font).color(color));
        }
        TrackMetaColumn::Comment => {
            let cmt = meta.comment.map(str::trim).filter(|s| !s.is_empty());
            let (label, color) = match cmt {
                Some(c) => (c, text_primary()),
                None => ("-", text_muted()),
            };
            ui.label(RichText::new(label).size(sub_font).color(color))
                .on_hover_text(cmt.unwrap_or(""));
        }
        TrackMetaColumn::Folder => {
            let folder_name = folder_name_from_path(meta.file_path);
            let color = if folder_name == "-" {
                text_muted()
            } else {
                text_primary()
            };
            ui.label(RichText::new(folder_name).size(sub_font).color(color))
                .on_hover_text(meta.file_path);
        }
        TrackMetaColumn::Source => {
            ui.label(
                RichText::new(meta.genre_source)
                    .size(sub_font)
                    .color(text_muted()),
            );
        }
        TrackMetaColumn::Size => {
            ui.label(RichText::new(format_bytes(meta.file_size)).size(row_font));
        }
        TrackMetaColumn::DateAdded => {
            ui.label(
                RichText::new(format_date_added(meta.processed_at))
                    .monospace()
                    .size(sub_font)
                    .color(text_muted()),
            )
            .on_hover_text(meta.processed_at);
        }
        TrackMetaColumn::Status => {
            let (lbl, col) = match meta.status {
                TrackStatus::Sorted => (
                    if in_place { "Tagged" } else { "Sorted" },
                    accent_emerald(),
                ),
                TrackStatus::Unknown => (
                    if in_place { "Untagged" } else { "UNKNOWN" },
                    accent_amber(),
                ),
                TrackStatus::Dupe => ("DUPES", accent_purple()),
            };
            status_pill(ui, lbl, col);
            if let Some((verdict, prob)) = ai_badge {
                let (ai_lbl, ai_col) = match verdict {
                    AiVerdict::LikelyAi => (format!("AI {:.0}%", prob * 100.0), accent_red()),
                    AiVerdict::Uncertain => (format!("AI? {:.0}%", prob * 100.0), accent_amber()),
                    AiVerdict::LikelyHuman => ("Human".to_string(), text_muted()),
                };
                ui.add_space(4.0);
                status_pill(ui, &ai_lbl, ai_col);
            }
        }
    }
}
