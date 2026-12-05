use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use directories::UserDirs;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::config::AppConfig;
use crate::db::normalize_db_path;
use crate::scanner::AudioFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum RiskLevel {
    #[default]
    Safe,
    Caution,
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafetyFinding {
    pub category: String,
    pub detail: String,
    pub severity: RiskLevel,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WatchFolderSafetyReport {
    pub watch_dir: PathBuf,
    pub risk_level: RiskLevel,
    pub audio_file_count: usize,
    pub zip_file_count: usize,
    pub sampled_tracks: usize,
    pub serato_tagged_tracks: usize,
    pub traktor_tagged_tracks: usize,
    pub genre_subfolder_count: usize,
    pub findings: Vec<SafetyFinding>,
}

impl WatchFolderSafetyReport {
    pub fn is_risky(&self) -> bool {
        self.risk_level != RiskLevel::Safe
    }

    fn push_finding(&mut self, category: impl Into<String>, detail: impl Into<String>, severity: RiskLevel) {
        if severity > self.risk_level {
            self.risk_level = severity;
        }
        self.findings.push(SafetyFinding {
            category: category.into(),
            detail: detail.into(),
            severity,
        });
    }
}

pub fn is_watch_dir_acknowledged(config: &AppConfig, watch_dir: &Path) -> bool {
    let norm = normalize_db_path(watch_dir);
    config.acknowledged_watch_dirs.iter().any(|p| p == &norm)
}

/// Fast read-only 4-layer inspection of `watch_dir` to warn users before moving files out of an
/// existing DJ / music library (Rekordbox, Serato, Traktor, Engine DJ, VirtualDJ, Apple Music, etc.).
pub fn inspect_watch_folder_safety(
    watch_dir: &Path,
    output_dir: Option<&Path>,
) -> WatchFolderSafetyReport {
    let mut report = WatchFolderSafetyReport {
        watch_dir: watch_dir.to_path_buf(),
        ..Default::default()
    };

    if !watch_dir.exists() {
        return report;
    }

    // Layer 1: System / drive-root / well-known music folder checks
    check_path_heuristics(watch_dir, output_dir, &mut report);

    // Layer 2: DJ & media software database markers in watch_dir, its ancestors, or drive root
    check_dj_marker_files(watch_dir, &mut report);

    // Layer 3: Cross-check local installed DJ software databases (read-only)
    check_local_dj_databases(watch_dir, &mut report);

    // Layer 4: Sample embedded Serato/Traktor cue & beatgrid tags + inspect folder layout
    check_audio_tags_and_structure(watch_dir, output_dir, &mut report);

    report
}

fn check_path_heuristics(
    watch_dir: &Path,
    output_dir: Option<&Path>,
    report: &mut WatchFolderSafetyReport,
) {
    if watch_dir.parent().is_none() {
        report.push_finding(
            "Drive Root Selected",
            format!(
                "{} is a drive root — scanning an entire drive will move every MP3/WAV across all folders.",
                watch_dir.display()
            ),
            RiskLevel::High,
        );
    }

    let norm_watch = normalize_db_path(watch_dir);

    if let Some(out) = output_dir {
        let norm_out = normalize_db_path(out);
        if norm_watch == norm_out {
            report.push_finding(
                "Same As Output Folder",
                "Watch Folder and Output Folder point to the same directory.",
                RiskLevel::High,
            );
        } else if norm_watch.len() < norm_out.len()
            && norm_out.starts_with(&norm_watch)
            && matches!(
                norm_out.as_bytes().get(norm_watch.len()),
                Some(b'\\') | Some(b'/')
            )
        {
            // Okay: output is nested inside watch (already ignored), just note if watch is broad.
        } else if norm_out.len() < norm_watch.len()
            && norm_watch.starts_with(&norm_out)
            && matches!(
                norm_watch.as_bytes().get(norm_out.len()),
                Some(b'\\') | Some(b'/')
            )
        {
            report.push_finding(
                "Inside Output Library",
                "Watch Folder is inside your already-sorted Output Folder, which will re-process sorted tracks.",
                RiskLevel::High,
            );
        }
    }

    if let Some(dirs) = UserDirs::new() {
        let norm_home = normalize_db_path(dirs.home_dir());
        if norm_watch == norm_home {
            report.push_finding(
                "User Home Folder",
                "This is your Windows user profile folder and likely contains personal audio libraries.",
                RiskLevel::High,
            );
        }
        if let Some(music_dir) = dirs.audio_dir() {
            let norm_music = normalize_db_path(music_dir);
            if norm_watch == norm_music
                || (norm_watch.starts_with(&norm_music)
                    && matches!(
                        norm_watch.as_bytes().get(norm_music.len()),
                        Some(b'\\') | Some(b'/')
                    ))
            {
                report.push_finding(
                    "Windows Music Library",
                    format!(
                        "{} is inside your standard Music library folder where DJ apps and Apple Music store tracks.",
                        watch_dir.display()
                    ),
                    RiskLevel::High,
                );
            }
        }
    }

    let lower_path = watch_dir.to_string_lossy().to_ascii_lowercase();
    for (needle, app_name) in [
        ("itunes", "Apple Music / iTunes"),
        ("apple music", "Apple Music"),
        ("pioneerdj", "Pioneer / Rekordbox"),
        ("rekordbox", "Rekordbox"),
        ("serato", "Serato"),
        ("traktor", "Traktor"),
        ("virtualdj", "VirtualDJ"),
        ("engine library", "Engine DJ"),
    ] {
        if lower_path.contains(needle) {
            report.push_finding(
                format!("{app_name} Path"),
                format!("Folder path contains \"{needle}\", which strongly indicates an existing {app_name} library."),
                RiskLevel::High,
            );
            break;
        }
    }
}

fn check_dj_marker_files(watch_dir: &Path, report: &mut WatchFolderSafetyReport) {
    let mut seen_labels: HashSet<&'static str> = HashSet::new();

    // Direct / ancestor checks
    for (depth, dir) in watch_dir.ancestors().take(6).enumerate() {
        let is_drive_root = dir.parent().is_none();

        if dir.join("_Serato_").is_dir() || dir.join("_Serato_Backup").is_dir() {
            let sev = if is_drive_root && depth > 0 {
                RiskLevel::Caution
            } else {
                RiskLevel::High
            };
            if seen_labels.insert("serato_dir") {
                report.push_finding(
                    "Serato Library Marker",
                    format!(
                        "Found _Serato_ metadata folder in {} (Serato indexes tracks on this drive/folder).",
                        dir.display()
                    ),
                    sev,
                );
            }
        }

        if dir.join("Engine Library").is_dir() {
            let m_db = dir.join("Engine Library").join("Database2").join("m.db");
            let referenced = if m_db.is_file() {
                sqlite_path_contains_folder(&m_db, "SELECT path FROM Track", watch_dir)
            } else {
                true
            };
            if (referenced || !is_drive_root) && seen_labels.insert("engine_dj") {
                report.push_finding(
                    "Engine DJ Library",
                    format!("Found Engine Library database at {}.", dir.display()),
                    RiskLevel::High,
                );
            }
        }

        if !is_drive_root || depth == 0 {
            for (rel, label) in [
                ("PIONEER", "Pioneer / Rekordbox"),
                ("rekordbox.xml", "Rekordbox XML"),
                ("datafile.edb", "Rekordbox Database"),
                ("collection.nml", "Traktor Collection"),
                ("Stripes", "Traktor Stripes"),
                ("Transients", "Traktor Transients"),
                ("VirtualDJ", "VirtualDJ Database"),
                ("iTunes Library.itl", "iTunes / Apple Music"),
                ("iTunes Music Library.xml", "iTunes / Apple Music"),
                ("Music Library.musiclibrary", "Apple Music"),
                ("djay Media Library.djayMediaLibrary", "Algoriddim djay"),
                ("MM5.DB", "MediaMonkey Library"),
            ] {
                if dir.join(rel).exists() && seen_labels.insert(rel) {
                    report.push_finding(
                        label,
                        format!("Found {} in {}.", rel, dir.display()),
                        RiskLevel::High,
                    );
                }
            }
        }
    }
}

fn check_local_dj_databases(watch_dir: &Path, report: &mut WatchFolderSafetyReport) {
    let norm_watch_slash = normalize_db_path(watch_dir).replace('\\', "/");
    let Some(dirs) = UserDirs::new() else {
        return;
    };
    let home = dirs.home_dir();

    // 1. Traktor collection.nml under Documents/Native Instruments/Traktor *
    if let Some(docs) = dirs.document_dir() {
        let ni_dir = docs.join("Native Instruments");
        if ni_dir.is_dir() {
            if let Ok(entries) = fs::read_dir(&ni_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.starts_with("traktor") {
                        let nml = entry.path().join("collection.nml");
                        if nml.is_file() && file_contains_path_variants(&nml, watch_dir, &norm_watch_slash) {
                            report.push_finding(
                                "Traktor Collection Match",
                                format!("Folder is referenced inside Traktor's collection ({}).", nml.display()),
                                RiskLevel::High,
                            );
                            break;
                        }
                    }
                }
            }
        }

        // 2. VirtualDJ database.xml
        let vdj_xml = docs.join("VirtualDJ").join("database.xml");
        if vdj_xml.is_file() && file_contains_path_variants(&vdj_xml, watch_dir, &norm_watch_slash) {
            report.push_finding(
                "VirtualDJ Database Match",
                format!("Folder is indexed in VirtualDJ ({}).", vdj_xml.display()),
                RiskLevel::High,
            );
        }
    }

    // 3. Mixxx SQLite database (%LOCALAPPDATA%\Mixxx\mixxxdb.sqlite)
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let mixxx_db = PathBuf::from(local_app_data)
            .join("Mixxx")
            .join("mixxxdb.sqlite");
        if mixxx_db.is_file()
            && sqlite_path_contains_folder(&mixxx_db, "SELECT directory FROM track_locations", watch_dir)
        {
            report.push_finding(
                "Mixxx Database Match",
                format!("Folder is indexed inside Mixxx ({}).", mixxx_db.display()),
                RiskLevel::High,
            );
        }
    }

    // 4. iTunes / Apple Music XML library
    let itunes_xml = home
        .join("Music")
        .join("iTunes")
        .join("iTunes Music Library.xml");
    if itunes_xml.is_file()
        && file_contains_path_variants(&itunes_xml, watch_dir, &norm_watch_slash)
    {
        report.push_finding(
            "iTunes / Apple Music XML Match",
            format!("Folder is referenced inside {}.", itunes_xml.display()),
            RiskLevel::High,
        );
    }
}

fn sqlite_path_contains_folder(db_path: &Path, query: &str, watch_dir: &Path) -> bool {
    let Ok(meta) = fs::metadata(db_path) else {
        return false;
    };
    if meta.len() > 128 * 1024 * 1024 {
        return false;
    }
    let Ok(conn) = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return false;
    };
    let Ok(mut stmt) = conn.prepare(query) else {
        return false;
    };
    let norm_watch = normalize_db_path(watch_dir).replace('\\', "/");
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, Option<String>>(0)) else {
        return false;
    };
    for row in rows.flatten().flatten() {
        let norm_row = row.replace('\\', "/").to_ascii_lowercase();
        if path_contains_or_under(&norm_row, &norm_watch) {
            return true;
        }
    }
    false
}

fn file_contains_path_variants(file_path: &Path, watch_dir: &Path, norm_watch_slash: &str) -> bool {
    let Ok(meta) = fs::metadata(file_path) else {
        return false;
    };
    // Guard against huge multi-hundred-MB XML files stalling the UI thread
    if meta.len() > 64 * 1024 * 1024 {
        return false;
    }
    let Ok(file) = File::open(file_path) else {
        return false;
    };
    let reader = BufReader::new(file);

    // Strip Windows drive root variant too (Traktor formats Windows paths as `/:Music/:Downloads/:...` or `C:/...`)
    let norm_watch_colon = norm_watch_slash.replace('/', "/:");
    let tail_marker = watch_dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let encoded_watch = norm_watch_slash.replace(' ', "%20");

    for line_res in reader.lines().take(250_000) {
        let Ok(line) = line_res else {
            break;
        };
        let lower = line.replace('\\', "/").to_ascii_lowercase();
        if lower.contains(norm_watch_slash)
            || lower.contains(&encoded_watch)
            || (!tail_marker.is_empty() && lower.contains(&norm_watch_colon))
        {
            return true;
        }
    }
    false
}

fn path_contains_or_under(candidate: &str, root: &str) -> bool {
    if candidate == root {
        return true;
    }
    if candidate.starts_with(root)
        && matches!(candidate.as_bytes().get(root.len()), Some(b'/') | Some(b'\\'))
    {
        return true;
    }
    // Also handle DJ library database referencing an ancestor or child of watch_dir
    root.starts_with(candidate)
        && matches!(root.as_bytes().get(candidate.len()), Some(b'/') | Some(b'\\'))
}

fn check_audio_tags_and_structure(
    watch_dir: &Path,
    output_dir: Option<&Path>,
    report: &mut WatchFolderSafetyReport,
) {
    let norm_out = output_dir.map(normalize_db_path);

    let known_genres: HashSet<&'static str> = [
        "house",
        "tech house",
        "deep house",
        "afro house",
        "melodic house",
        "progressive house",
        "techno",
        "minimal",
        "trance",
        "psytrance",
        "drum & bass",
        "drum and bass",
        "dnb",
        "dubstep",
        "hip-hop",
        "hip hop",
        "rap",
        "r&b",
        "pop",
        "rock",
        "ambient",
        "breaks",
        "breakbeat",
        "garage",
        "uk garage",
        "disco",
        "funk",
        "electro",
        "electronica",
        "hardstyle",
        "trap",
        "bass",
        "lofi",
        "lo-fi",
        "edm",
    ]
    .into_iter()
    .collect();

    if let Ok(entries) = fs::read_dir(watch_dir) {
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if known_genres.contains(name.as_str()) {
                    report.genre_subfolder_count += 1;
                }
            }
        }
    }

    if report.genre_subfolder_count >= 4 {
        report.push_finding(
            "Existing Genre Folders Detected",
            format!(
                "Found {} genre-named subfolders directly inside this folder — it looks like an already-sorted music library.",
                report.genre_subfolder_count
            ),
            RiskLevel::High,
        );
    }

    let walker = WalkDir::new(watch_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let p = e.path();
            if e.file_type().is_dir() {
                if let Some(ref out) = norm_out {
                    if normalize_db_path(p) == *out {
                        return false;
                    }
                }
            }
            true
        });

    const MAX_WALK_ENTRIES: usize = 3_000;
    const MAX_TAG_SAMPLE: usize = 25;

    for (seen, entry_res) in walker.enumerate() {
        if seen >= MAX_WALK_ENTRIES {
            break;
        }
        let Ok(entry) = entry_res else {
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
        if AudioFormat::from_path(p).is_some() {
            report.audio_file_count += 1;
            if report.sampled_tracks < MAX_TAG_SAMPLE {
                report.sampled_tracks += 1;
                let (has_serato, has_traktor) = probe_dj_tag_markers(p);
                if has_serato {
                    report.serato_tagged_tracks += 1;
                }
                if has_traktor {
                    report.traktor_tagged_tracks += 1;
                }
            }
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            report.zip_file_count += 1;
        }
    }

    if report.serato_tagged_tracks > 0 || report.traktor_tagged_tracks > 0 {
        let mut details = Vec::new();
        if report.serato_tagged_tracks > 0 {
            details.push(format!(
                "{}/{} sampled tracks contain Serato cue/beatgrid tags",
                report.serato_tagged_tracks, report.sampled_tracks
            ));
        }
        if report.traktor_tagged_tracks > 0 {
            details.push(format!(
                "{}/{} sampled tracks contain Traktor analysis tags",
                report.traktor_tagged_tracks, report.sampled_tracks
            ));
        }
        report.push_finding(
            "Embedded DJ Analysis Tags",
            format!("{}. Moving these files may break existing DJ playlists and hot cues.", details.join(" and ")),
            RiskLevel::High,
        );
    }

    if report.audio_file_count >= 100 {
        report.push_finding(
            "Large Audio Collection",
            format!(
                "Found at least {} existing audio file(s) here. Double-check this is an incoming Downloads inbox rather than your permanent music library.",
                report.audio_file_count
            ),
            RiskLevel::Caution,
        );
    }
}

/// Scans the header/tag region of an audio file (first 160 KB) for Serato / Traktor embedded chunks.
fn probe_dj_tag_markers(path: &Path) -> (bool, bool) {
    let Ok(mut f) = File::open(path) else {
        return (false, false);
    };
    let mut buf = vec![0u8; 160 * 1024];
    let Ok(n) = f.read(&mut buf) else {
        return (false, false);
    };
    let slice = &buf[..n];
    let has_serato = contains_subslice(slice, b"Serato Markers_")
        || contains_subslice(slice, b"Serato Markers2")
        || contains_subslice(slice, b"Serato BeatGrid")
        || contains_subslice(slice, b"Serato Autotags")
        || contains_subslice(slice, b"Serato Analysis")
        || contains_subslice(slice, b"Serato Overview");
    let has_traktor = contains_subslice(slice, b"TRAKTOR4");
    (has_serato, has_traktor)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}
