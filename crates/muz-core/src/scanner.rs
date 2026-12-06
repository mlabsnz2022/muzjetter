use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use tracing::warn;
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::config::AmbiguousZipPolicy;
use crate::db::{normalize_db_path, CatalogDb};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioFormat {
    Mp3,
    Wav,
    Flac,
    Aiff,
    M4a,
}

impl AudioFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("mp3") {
            Some(Self::Mp3)
        } else if ext.eq_ignore_ascii_case("wav") {
            Some(Self::Wav)
        } else if ext.eq_ignore_ascii_case("flac") {
            Some(Self::Flac)
        } else if ext.eq_ignore_ascii_case("aiff") || ext.eq_ignore_ascii_case("aif") {
            Some(Self::Aiff)
        } else if ext.eq_ignore_ascii_case("m4a") {
            Some(Self::M4a)
        } else {
            None
        }
    }

    pub fn ext_str(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Aiff => "aiff",
            Self::M4a => "m4a",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZipKind {
    MusicTracks,
    SamplePack,
    AppPackage,
    Ambiguous,
}

#[derive(Debug, Clone)]
pub struct ZipGenericEntry {
    pub index: usize,
    pub enclosed_path: PathBuf,
    pub uncompressed_size: u64,
    pub crc32: u32,
}

#[derive(Debug, Clone)]
pub struct ZipAudioEntry {
    pub index: usize,
    pub enclosed_path: PathBuf,
    pub file_name: String,
    pub parent_folder_name: Option<String>,
    pub format: AudioFormat,
    pub uncompressed_size: u64,
    pub crc32: u32,
}

#[derive(Debug, Clone)]
pub enum DiscoveredItem {
    LooseAudio {
        path: PathBuf,
        format: AudioFormat,
        size: u64,
        mtime_epoch: i64,
    },
    ZipArchive {
        path: PathBuf,
        size: u64,
        mtime_epoch: i64,
        kind: ZipKind,
        audio_entries: Vec<ZipAudioEntry>,
        all_entries: Vec<ZipGenericEntry>,
        non_audio_names: Vec<String>,
        total_uncompressed_bytes: u64,
        classification_reason: String,
        avg_audio_duration_secs: Option<f64>,
        unreadable_entries: usize,
    },
    UnreadableZip {
        path: PathBuf,
        size: u64,
        mtime_epoch: i64,
        error: String,
    },
}

impl DiscoveredItem {
    pub fn path(&self) -> &Path {
        match self {
            Self::LooseAudio { path, .. }
            | Self::ZipArchive { path, .. }
            | Self::UnreadableZip { path, .. } => path,
        }
    }
}

#[derive(Debug, Default)]
pub struct ScanOutput {
    pub items: Vec<DiscoveredItem>,
    pub skipped_already_processed_zips: usize,
    pub skipped_already_scanned: usize,
    pub errors: Vec<String>,
}

/// Recursively scans `watch_dir` for new or modified `.mp3`, `.wav`, and `.zip` files.
/// When `pack_and_app_mode` is true, ignores loose `.mp3`/`.wav` files completely (without recording them)
/// and classifies every non-empty ZIP archive strictly as either `AppPackage` (`APPS\`) or `SamplePack` (`SAMPLEPACKS\`).
/// Skips files already recorded in `CatalogDb` for `watch_dir`, and skips `output_dir` / `.muzjetter_tmp`.
pub fn scan_watch_directory(
    watch_dir: &Path,
    output_dir: Option<&Path>,
    db: Option<&CatalogDb>,
    record_empty_zips: bool,
    pack_and_app_mode: bool,
    ambiguous_policy: AmbiguousZipPolicy,
    custom_sample_keywords: &[String],
) -> ScanOutput {
    let mut result = ScanOutput::default();
    if !watch_dir.exists() {
        return result;
    }

    let norm_output = output_dir.map(normalize_db_path);
    let scanned_map = db
        .and_then(|d| {
            d.load_scanned_map_for_root_filtered(watch_dir, !pack_and_app_mode)
                .ok()
        })
        .unwrap_or_default();

    let walker = WalkDir::new(watch_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            let p = entry.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == ".muzjetter_tmp")
            {
                return false;
            }
            if let Some(ref out) = norm_output {
                if normalize_db_path(p) == *out {
                    return false;
                }
            }
            true
        });

    for entry_res in walker {
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                result.errors.push(format!("Walk error: {err}"));
                continue;
            }
        };

        if !entry.file_type().is_file() {
            continue;
        }

        let path = entry.path().to_path_buf();

        if let Some(format) = AudioFormat::from_path(&path) {
            if pack_and_app_mode {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size = meta.len();
            let mtime_epoch = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let norm_file = normalize_db_path(&path);
            if let Some(&(prev_size, prev_mtime)) = scanned_map.get(&norm_file) {
                if prev_size == size && (prev_mtime - mtime_epoch).abs() <= 2 {
                    result.skipped_already_scanned += 1;
                    continue;
                }
            }

            result.items.push(DiscoveredItem::LooseAudio {
                path,
                format,
                size,
                mtime_epoch,
            });
            continue;
        }

        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let size = meta.len();
            let mtime_epoch = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            let norm_file = normalize_db_path(&path);
            if let Some(&(prev_size, prev_mtime)) = scanned_map.get(&norm_file) {
                if prev_size == size && (prev_mtime - mtime_epoch).abs() <= 2 {
                    result.skipped_already_scanned += 1;
                    result.skipped_already_processed_zips += 1;
                    continue;
                }
            }

            if let Some(catalog) = db {
                if catalog
                    .is_zip_already_processed_filtered(&path, size, mtime_epoch, !pack_and_app_mode)
                    .unwrap_or(false)
                {
                    result.skipped_already_scanned += 1;
                    result.skipped_already_processed_zips += 1;
                    continue;
                }
            }

            match inspect_zip_archive(
                &path,
                size,
                mtime_epoch,
                pack_and_app_mode,
                ambiguous_policy,
                custom_sample_keywords,
            ) {
                Ok(Some(item)) => result.items.push(item),
                Ok(None) => {
                    // Non-music ZIP (0 audio files inside) - leave untouched and remember it.
                    if record_empty_zips {
                        if let Some(catalog) = db {
                            let _ = catalog.record_scanned_source_file(
                                watch_dir,
                                &path,
                                "non_audio_zip",
                                size,
                                mtime_epoch,
                                "skipped_empty",
                                Some("No audio files inside archive"),
                            );
                        }
                    }
                }
                Err(err) => {
                    warn!(
                        "Unreadable or corrupt ZIP {}: {err} (queuing for ERRORED)",
                        path.display()
                    );
                    result.items.push(DiscoveredItem::UnreadableZip {
                        path,
                        size,
                        mtime_epoch,
                        error: err.to_string(),
                    });
                }
            }
        }
    }

    // Deterministic order: shallowest / alphabetical path first
    result.items.sort_by(|a, b| {
        let da = a.path().components().count();
        let db = b.path().components().count();
        da.cmp(&db).then_with(|| a.path().cmp(b.path()))
    });

    result
}

pub fn inspect_zip_archive(
    path: &Path,
    size: u64,
    mtime_epoch: i64,
    pack_and_app_mode: bool,
    ambiguous_policy: AmbiguousZipPolicy,
    custom_sample_keywords: &[String],
) -> anyhow::Result<Option<DiscoveredItem>> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut audio_entries = Vec::new();
    let mut all_entries = Vec::new();
    let mut non_audio_names = Vec::new();
    let mut audio_uncompressed_bytes = 0u64;
    let mut all_uncompressed_bytes = 0u64;
    let mut unreadable_entries = 0usize;
    let mut last_entry_err: Option<String> = None;

    for i in 0..archive.len() {
        let entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(err) => {
                unreadable_entries += 1;
                last_entry_err = Some(err.to_string());
                continue;
            }
        };
        if entry.is_dir() {
            continue;
        }

        // Zip-Slip guard: skip any entry with unsafe traversal components.
        let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };

        let Some(file_name) = enclosed
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string)
        else {
            continue;
        };

        // Skip macOS resource fork junk files like `._Track.mp3` inside `__MACOSX`
        if file_name.starts_with("._")
            || enclosed
                .components()
                .any(|c| c.as_os_str() == "__MACOSX")
        {
            continue;
        }

        let uncompressed_size = entry.size();
        let crc32 = entry.crc32();
        all_uncompressed_bytes = all_uncompressed_bytes.saturating_add(uncompressed_size);
        all_entries.push(ZipGenericEntry {
            index: i,
            enclosed_path: enclosed.clone(),
            uncompressed_size,
            crc32,
        });

        if let Some(format) = AudioFormat::from_path(&enclosed) {
            audio_uncompressed_bytes = audio_uncompressed_bytes.saturating_add(uncompressed_size);
            let parent_folder_name = enclosed
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);

            audio_entries.push(ZipAudioEntry {
                index: i,
                enclosed_path: enclosed,
                file_name,
                parent_folder_name,
                format,
                uncompressed_size,
                crc32,
            });
        } else {
            non_audio_names.push(enclosed.to_string_lossy().to_string());
        }
    }

    if all_entries.is_empty() {
        if unreadable_entries > 0 {
            return Ok(Some(DiscoveredItem::UnreadableZip {
                path: path.to_path_buf(),
                size,
                mtime_epoch,
                error: last_entry_err
                    .unwrap_or_else(|| "ZIP entries could not be read".to_string()),
            }));
        }
        return Ok(None);
    }

    let peek = if pack_and_app_mode || all_entries.iter().any(has_app_indicator) {
        ZipPeekStats::default()
    } else {
        peek_zip_contents(&mut archive, &audio_entries, &all_entries)
    };

    let Some(decision) = classify_zip_detailed(
        path,
        &audio_entries,
        &all_entries,
        &peek,
        pack_and_app_mode,
        ambiguous_policy,
        custom_sample_keywords,
    ) else {
        return Ok(None);
    };

    let total_uncompressed_bytes = match decision.kind {
        ZipKind::MusicTracks => audio_uncompressed_bytes,
        ZipKind::SamplePack | ZipKind::AppPackage | ZipKind::Ambiguous => all_uncompressed_bytes,
    };

    Ok(Some(DiscoveredItem::ZipArchive {
        path: path.to_path_buf(),
        size,
        mtime_epoch,
        kind: decision.kind,
        audio_entries,
        all_entries,
        non_audio_names,
        total_uncompressed_bytes,
        classification_reason: decision.reason,
        avg_audio_duration_secs: peek.avg_duration_secs,
        unreadable_entries,
    }))
}

const APP_EXTENSIONS: &[&str] = &[
    "exe", "msi", "msp", "msu", "bat", "cmd", "ps1", "vbs", "dll", "vst", "vst2", "vst3", "clap",
    "aax", "aaxplugin", "component", "pkg", "mpkg", "dmg", "appimage", "deb", "rpm", "so", "dylib",
    "appx", "msix", "inf", "cab", "reg", "iso", "sh", "command", "lic",
];

const APP_BUNDLE_SUFFIXES: &[&str] = &[".vst3", ".app", ".component", ".aaxplugin", ".bundle", ".framework"];

const APP_FOLDER_MARKERS: &[&str] = &[
    "win64",
    "x64",
    "macos",
    "macosx",
    "vst3",
    "vst2",
    "aax",
    "installer",
    "setup",
    "standalone",
];

const BENIGN_NON_AUDIO_EXTENSIONS: &[&str] = &[
    "txt", "md", "nfo", "pdf", "rtf", "doc", "docx", "jpg", "jpeg", "png", "gif", "webp", "bmp",
    "mid", "midi", "fxp", "fxb", "vstpreset", "aupreset", "nmsv", "ksd", "adg", "alc", "als",
    "alp", "adv", "asd", "flp", "fst", "rx2", "rex", "sf2", "sfz", "nki", "nkm", "exs", "sxt",
    "h2p", "vital", "vitalbank", "phaseplant", "xpm", "mpcpattern", "aif", "aiff", "flac", "ogg",
    "url", "webloc", "html", "htm", "json", "xml", "csv", "ds_store",
];

const PRODUCTION_EXTRA_EXTENSIONS: &[&str] = &[
    "mid", "midi", "fxp", "fxb", "vstpreset", "aupreset", "nmsv", "ksd", "adg", "alc", "als",
    "alp", "adv", "asd", "flp", "fst", "rx2", "rex", "sf2", "sfz", "nki", "nkm", "exs", "sxt",
    "h2p", "vital", "vitalbank", "phaseplant", "xpm", "mpcpattern", "aif", "aiff",
];

const SAMPLE_PACK_KEYWORDS: &[&str] = &[
    "sample pack",
    "samplepack",
    "sample market",
    "one-shots",
    "oneshots",
    "one shots",
    "drum kit",
    "drumkit",
    "construction kit",
    "soundbank",
    "soundset",
    "preset pack",
    "midi pack",
    "producer pack",
    "toolkit",
    "loops",
    "stems",
    "splice",
    "loopmasters",
    "cymatics",
    "vengeance",
    "sample magic",
    "zenhiser",
    "black octopus",
    "ghosthack",
];

const PRODUCER_FOLDER_TERMS: &[(&str, &str)] = &[
    ("loop", "loops"),
    ("one shot", "oneshots"),
    ("one-shot", "oneshots"),
    ("oneshot", "oneshots"),
    ("drum", "drums"),
    ("kick", "kicks"),
    ("snare", "snares"),
    ("clap", "claps"),
    ("hat", "hats"),
    ("perc", "percs"),
    ("top", "tops"),
    ("bass", "bass"),
    ("808", "808s"),
    ("synth", "synths"),
    ("lead", "leads"),
    ("pad", "pads"),
    ("chord", "chords"),
    ("arp", "arps"),
    ("vocal", "vocals"),
    ("vox", "vocals"),
    ("sfx", "fx"),
    ("fx", "fx"),
    ("riser", "fx"),
    ("impact", "fx"),
    ("sweep", "fx"),
    ("fill", "fills"),
    ("stem", "stems"),
    ("kit", "kits"),
    ("midi", "midi"),
    ("preset", "presets"),
    ("serum", "presets"),
    ("vital", "presets"),
    ("kontakt", "presets"),
    ("ableton", "daw"),
    ("rex", "loops"),
    ("foley", "fx"),
    ("texture", "textures"),
    ("synth", "synths"),
];

const PRODUCER_FILENAME_TOKENS: &[&str] = &[
    "kick", "snare", "clap", "hat", "hihat", "perc", "top", "loop", "oneshot", "one-shot",
    "one_shot", "stab", "riser", "impact", "sweep", "fill", "foley", "dry", "wet", "nokick",
    "fullmix", "stem", "chord", "arp", "pluck", "808",
];

const DJ_MIX_MARKERS: &[&str] = &[
    "original mix",
    "extended mix",
    "club mix",
    "dub mix",
    "radio edit",
    "(vip)",
    "remix)",
    "bootleg)",
    "rework)",
    "edit)",
];

#[derive(Debug, Default)]
struct ZipPeekStats {
    durations_secs: Vec<f64>,
    avg_duration_secs: Option<f64>,
    median_duration_secs: Option<f64>,
    tagged_count: usize,
    peeked_audio_count: usize,
    executable_magic_found: bool,
}

#[derive(Debug)]
struct ZipClassification {
    kind: ZipKind,
    reason: String,
}

pub fn classify_zip(
    zip_path: &Path,
    audio_entries: &[ZipAudioEntry],
    all_entries: &[ZipGenericEntry],
    pack_and_app_mode: bool,
) -> Option<ZipKind> {
    classify_zip_detailed(
        zip_path,
        audio_entries,
        all_entries,
        &ZipPeekStats::default(),
        pack_and_app_mode,
        AmbiguousZipPolicy::AutoBestGuess,
        &[],
    )
    .map(|d| d.kind)
}

fn classify_zip_detailed(
    zip_path: &Path,
    audio_entries: &[ZipAudioEntry],
    all_entries: &[ZipGenericEntry],
    peek: &ZipPeekStats,
    pack_and_app_mode: bool,
    ambiguous_policy: AmbiguousZipPolicy,
    custom_sample_keywords: &[String],
) -> Option<ZipClassification> {
    if all_entries.is_empty() {
        return None;
    }

    if peek.executable_magic_found || all_entries.iter().any(has_app_indicator) {
        return Some(ZipClassification {
            kind: ZipKind::AppPackage,
            reason: "Contains executable, installer, or plugin bundle files".to_string(),
        });
    }

    if has_app_folder_structure(audio_entries, all_entries) {
        return Some(ZipClassification {
            kind: ZipKind::AppPackage,
            reason: "Folder structure indicates an application or plugin installer".to_string(),
        });
    }

    if pack_and_app_mode {
        return Some(ZipClassification {
            kind: ZipKind::SamplePack,
            reason: "Packs & Apps mode active".to_string(),
        });
    }

    if audio_entries.is_empty() {
        return None;
    }

    let total = audio_entries.len();
    let mut sample_score: i32 = 0;
    let mut music_score: i32 = 0;
    let mut reasons: Vec<String> = Vec::new();

    let tagged_ratio = if peek.peeked_audio_count > 0 {
        peek.tagged_count as f64 / peek.peeked_audio_count as f64
    } else {
        0.0
    };

    // 1. Metadata tags & DJ release structure (strong MusicTracks signals)
    if peek.peeked_audio_count > 0 && tagged_ratio >= 0.50 {
        music_score += 45;
        reasons.push(format!(
            "{}/{} sampled files have ID3/RIFF track tags",
            peek.tagged_count, peek.peeked_audio_count
        ));
    }

    let dash_sep_count = audio_entries
        .iter()
        .filter(|e| e.file_name.contains(" - "))
        .count();
    if dash_sep_count * 2 >= total {
        music_score += 30;
        reasons.push("Artist - Title filenames".to_string());
    }

    let dj_mix_count = audio_entries
        .iter()
        .filter(|e| {
            let lower = e.file_name.to_ascii_lowercase();
            DJ_MIX_MARKERS.iter().any(|m| lower.contains(m))
        })
        .count();
    if dj_mix_count > 0 && (dj_mix_count as f64 / total as f64) >= 0.40 {
        music_score += 35;
        reasons.push("DJ mix/remix naming".to_string());
    }

    let zip_lower = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if ["beatport", "traxsource", "promo", "top 100", "chart", "_ep", " ep", "album", "va -"]
        .iter()
        .any(|kw| zip_lower.contains(kw))
    {
        music_score += 20;
    }

    // 2. Exact audio durations from WAV/MP3 headers inside the ZIP
    if !peek.durations_secs.is_empty() {
        let sampled_len = peek.durations_secs.len();
        let avg_d = peek.avg_duration_secs.unwrap_or(0.0);
        let med_d = peek.median_duration_secs.unwrap_or(avg_d);
        let short_dur_count = peek.durations_secs.iter().filter(|&&d| d < 65.0).count();
        let one_shot_count = peek.durations_secs.iter().filter(|&&d| d < 6.0).count();
        let long_track_count = peek.durations_secs.iter().filter(|&&d| d >= 110.0).count();

        reasons.push(format!("avg audio {:.0}s", avg_d));

        if med_d >= 140.0 && (long_track_count as f64 / sampled_len as f64) >= 0.70 {
            music_score += 45;
        } else if tagged_ratio < 0.50 {
            if total >= 4 && med_d < 65.0 {
                sample_score += 50;
            } else if total >= 3 && (short_dur_count as f64 / sampled_len as f64) >= 0.60 {
                sample_score += 35;
            }
            if total >= 4 && one_shot_count >= 2 {
                sample_score += 40;
            }
        }
    }

    // 3. Subfolder taxonomy (Kicks/, Percs/, Loops/, FX/, Drums/, Bass/, etc.)
    let folder_cats = count_distinct_producer_subfolders(audio_entries, all_entries);
    if folder_cats >= 2 {
        sample_score += 65;
        reasons.push(format!("{folder_cats} producer folder categories"));
    } else if folder_cats == 1 {
        sample_score += 25;
        reasons.push("producer subfolder".to_string());
    }

    // 4. Companion production files (.mid, .vital, .fxp, .nki, .als, etc.)
    let has_production_extras = all_entries.iter().any(|e| {
        e.enclosed_path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| {
                let lower = x.to_ascii_lowercase();
                PRODUCTION_EXTRA_EXTENSIONS.iter().any(|p| *p == lower)
            })
    });
    if has_production_extras {
        sample_score += 40;
        reasons.push("includes MIDI/preset/DAW files".to_string());
    }

    // 5. Producer keywords in ZIP name or inner paths (+ user custom keywords)
    let matched_custom = custom_sample_keywords
        .iter()
        .map(|k| k.trim().to_ascii_lowercase())
        .filter(|k| !k.is_empty())
        .any(|kw| {
            zip_lower.contains(&kw)
                || all_entries
                    .iter()
                    .any(|e| e.enclosed_path.to_string_lossy().to_ascii_lowercase().contains(&kw))
        });
    if matched_custom {
        sample_score += 80;
        reasons.push("matched custom sample-pack keyword".to_string());
    }

    let has_pack_keyword = SAMPLE_PACK_KEYWORDS.iter().any(|kw| zip_lower.contains(kw))
        || all_entries.iter().any(|e| {
            let p = e.enclosed_path.to_string_lossy().to_ascii_lowercase();
            SAMPLE_PACK_KEYWORDS.iter().any(|kw| p.contains(kw))
        });
    if has_pack_keyword {
        sample_score += 45;
        reasons.push("sample pack keywords".to_string());
    }

    // 6. Sequential trailing numbers & producer filename tokens
    let sequential_count = count_sequential_audio_files(audio_entries);
    let sequential_ratio = sequential_count as f64 / total as f64;
    if total >= 4 && (sequential_count >= 4 || (sequential_count >= 3 && sequential_ratio >= 0.40))
    {
        sample_score += 35;
        reasons.push(format!("{sequential_count} sequentially numbered files"));
    }

    let token_count = count_producer_token_filenames(audio_entries);
    if total >= 3 && (token_count as f64 / total as f64) >= 0.40 {
        sample_score += 35;
        reasons.push("producer sample filename tokens".to_string());
    }

    // Fallback check when unit tests invoke classify_zip directly without peek stats
    if peek.peeked_audio_count == 0 && total >= 15 {
        let short_by_size = audio_entries
            .iter()
            .filter(|e| is_short_sample_size(e.format, e.uncompressed_size))
            .count();
        if (short_by_size as f64 / total as f64) >= 0.80 {
            sample_score += 40;
        }
    }

    // A 1-2 file archive with zero sample-pack cues is a single/duo track drop rather than an ambiguous pack
    if total <= 2 && sample_score == 0 {
        music_score += 25;
        reasons.push("single/duo audio drop".to_string());
    }

    let summary_reason = if reasons.is_empty() {
        format!("{total} audio file(s), sample={sample_score} vs music={music_score}")
    } else {
        format!(
            "{total} audio file(s) ({}; score: pack {sample_score} vs music {music_score})",
            reasons.join(", ")
        )
    };

    let kind = if sample_score >= music_score + 20 {
        ZipKind::SamplePack
    } else if music_score >= sample_score + 20 {
        ZipKind::MusicTracks
    } else {
        match ambiguous_policy {
            AmbiguousZipPolicy::AskBeforeExtracting => ZipKind::Ambiguous,
            AmbiguousZipPolicy::DefaultToSamplePack => ZipKind::SamplePack,
            AmbiguousZipPolicy::AutoBestGuess => {
                if music_score > sample_score {
                    ZipKind::MusicTracks
                } else {
                    ZipKind::SamplePack
                }
            }
        }
    };

    Some(ZipClassification {
        kind,
        reason: summary_reason,
    })
}

fn has_app_indicator(entry: &ZipGenericEntry) -> bool {
    if let Some(ext) = entry.enclosed_path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if APP_EXTENSIONS.iter().any(|e| *e == lower) {
            return true;
        }
    }

    for comp in entry.enclosed_path.components() {
        let part = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if APP_BUNDLE_SUFFIXES.iter().any(|suf| part.ends_with(suf)) {
            return true;
        }
    }

    false
}

fn has_app_folder_structure(audio_entries: &[ZipAudioEntry], all_entries: &[ZipGenericEntry]) -> bool {
    if !audio_entries.is_empty() {
        return false;
    }
    all_entries.iter().any(|entry| {
        entry.enclosed_path.components().any(|comp| {
            let part = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
            APP_FOLDER_MARKERS.iter().any(|m| part == *m)
        })
    })
}

fn count_distinct_producer_subfolders(
    audio_entries: &[ZipAudioEntry],
    all_entries: &[ZipGenericEntry],
) -> usize {
    let mut matched_cats: HashSet<&'static str> = HashSet::new();
    let check_path = |p: &Path, cats: &mut HashSet<&'static str>| {
        let Some(parent) = p.parent() else {
            return;
        };
        for comp in parent.components() {
            let part = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
            if part.is_empty() {
                continue;
            }
            for &(term, cat) in PRODUCER_FOLDER_TERMS {
                if part == term
                    || part.ends_with(&format!(" {term}"))
                    || part.ends_with(&format!("_{term}"))
                    || part.ends_with(&format!("-{term}"))
                    || part.starts_with(&format!("{term} "))
                    || part.starts_with(&format!("{term}_"))
                    || part.starts_with(&format!("{term}-"))
                    || (term.len() >= 4 && part.contains(term))
                {
                    cats.insert(cat);
                }
            }
        }
    };

    for e in audio_entries {
        check_path(&e.enclosed_path, &mut matched_cats);
    }
    for e in all_entries {
        check_path(&e.enclosed_path, &mut matched_cats);
    }
    matched_cats.len()
}

fn count_producer_token_filenames(audio_entries: &[ZipAudioEntry]) -> usize {
    audio_entries
        .iter()
        .filter(|e| {
            let stem = Path::new(&e.file_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            stem.split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| PRODUCER_FILENAME_TOKENS.contains(&tok))
        })
        .count()
}

fn peek_zip_contents(
    archive: &mut ZipArchive<File>,
    audio_entries: &[ZipAudioEntry],
    all_entries: &[ZipGenericEntry],
) -> ZipPeekStats {
    let mut stats = ZipPeekStats::default();

    // Check up to 8 suspicious extensionless/unknown non-audio entries for executable magic bytes
    let mut inspected_bins = 0usize;
    for entry in all_entries {
        if inspected_bins >= 8 {
            break;
        }
        if AudioFormat::from_path(&entry.enclosed_path).is_some() {
            continue;
        }
        let ext_lower = entry
            .enclosed_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        let is_benign = ext_lower
            .as_deref()
            .is_some_and(|e| BENIGN_NON_AUDIO_EXTENSIONS.contains(&e));
        if is_benign {
            continue;
        }
        inspected_bins += 1;
        if let Ok(mut f) = archive.by_index(entry.index) {
            let mut magic = [0u8; 16];
            if let Ok(n) = f.read(&mut magic) {
                if peek_executable_magic(&magic[..n]) {
                    stats.executable_magic_found = true;
                    return stats;
                }
            }
        }
    }

    if audio_entries.is_empty() {
        return stats;
    }

    let max_samples = 24usize;
    let step = (audio_entries.len() / max_samples).max(1);
    let sampled: Vec<&ZipAudioEntry> = audio_entries.iter().step_by(step).take(max_samples).collect();

    for entry in sampled {
        let Ok(mut f) = archive.by_index(entry.index) else {
            continue;
        };
        let cap = match entry.format {
            AudioFormat::Wav | AudioFormat::Aiff => 4096,
            AudioFormat::Flac => 8192,
            AudioFormat::Mp3 | AudioFormat::M4a => 65536,
        };
        let mut buf = vec![0u8; cap];
        let mut filled = 0usize;
        while filled < cap {
            match f.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => break,
            }
        }
        buf.truncate(filled);

        let (dur, has_tags) = match entry.format {
            AudioFormat::Wav => peek_wav_info(&buf, entry.uncompressed_size),
            AudioFormat::Mp3 => peek_mp3_info(&buf, entry.uncompressed_size),
            AudioFormat::Flac => peek_flac_info(&buf),
            AudioFormat::Aiff => peek_aiff_info(&buf),
            AudioFormat::M4a => peek_m4a_info(&buf),
        };
        stats.peeked_audio_count += 1;
        if has_tags {
            stats.tagged_count += 1;
        }
        if let Some(d) = dur {
            if d.is_finite() && d > 0.0 {
                stats.durations_secs.push(d);
            }
        }
    }

    if !stats.durations_secs.is_empty() {
        let sum: f64 = stats.durations_secs.iter().sum();
        stats.avg_duration_secs = Some(sum / stats.durations_secs.len() as f64);
        let mut sorted = stats.durations_secs.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        stats.median_duration_secs = Some(sorted[sorted.len() / 2]);
    }

    stats
}

fn peek_executable_magic(header: &[u8]) -> bool {
    if header.len() < 4 {
        return false;
    }
    // Windows PE (`MZ`), Linux ELF (`\x7fELF`), Mach-O, Windows MSI/OLE compound doc
    header.starts_with(b"MZ")
        || header.starts_with(b"\x7fELF")
        || header.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])
        || header.starts_with(&[0xFE, 0xED, 0xFA, 0xCE])
        || header.starts_with(&[0xFE, 0xED, 0xFA, 0xCF])
        || header.starts_with(&[0xCE, 0xFA, 0xED, 0xFE])
        || header.starts_with(&[0xCF, 0xFA, 0xED, 0xFE])
        || header.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE])
}

fn peek_wav_info(header: &[u8], uncompressed_size: u64) -> (Option<f64>, bool) {
    if header.len() < 12 || &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return (None, false);
    }

    let mut pos = 12usize;
    let mut byte_rate = 0u32;
    let mut data_bytes: Option<u64> = None;
    let mut has_tags = false;

    while pos + 8 <= header.len() {
        let id = &header[pos..pos + 4];
        let sz = u32::from_le_bytes([
            header[pos + 4],
            header[pos + 5],
            header[pos + 6],
            header[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;

        if id == b"fmt " && sz >= 16 && payload_start + 12 <= header.len() {
            byte_rate = u32::from_le_bytes([
                header[payload_start + 8],
                header[payload_start + 9],
                header[payload_start + 10],
                header[payload_start + 11],
            ]);
        } else if id == b"data" {
            data_bytes = Some(sz as u64);
        } else if (id == b"id3 " || id == b"ID3 ") && sz > 10 {
            has_tags = true;
        } else if id == b"LIST"
            && payload_start + 4 <= header.len()
            && &header[payload_start..payload_start + 4] == b"INFO"
        {
            let info_end = (payload_start + sz).min(header.len());
            let slice = &header[payload_start + 4..info_end];
            if slice.windows(4).any(|w| matches!(w, b"IART" | b"INAM" | b"IGNR")) {
                has_tags = true;
            }
        }

        let padded = sz.saturating_add(1) & !1;
        pos = match payload_start.checked_add(padded) {
            Some(next) if next > pos => next,
            _ => break,
        };
    }

    let dur = if byte_rate > 0 {
        let bytes = data_bytes.unwrap_or_else(|| uncompressed_size.saturating_sub(44));
        Some(bytes as f64 / byte_rate as f64)
    } else {
        None
    };

    (dur, has_tags)
}

fn peek_mp3_info(bytes: &[u8], uncompressed_size: u64) -> (Option<f64>, bool) {
    let mut has_tags = false;
    let mut scan_start = 0usize;

    if bytes.len() >= 10 && &bytes[0..3] == b"ID3" {
        let id3_size = ((bytes[6] as usize & 0x7f) << 21)
            | ((bytes[7] as usize & 0x7f) << 14)
            | ((bytes[8] as usize & 0x7f) << 7)
            | (bytes[9] as usize & 0x7f);
        let tag_end = (10 + id3_size).min(bytes.len());
        if bytes[10..tag_end]
            .windows(4)
            .any(|w| matches!(w, b"TPE1" | b"TIT2" | b"TCON" | b"TALB"))
        {
            has_tags = true;
        }
        scan_start = (10 + id3_size).min(bytes.len());
    }

    if uncompressed_size >= 128 && bytes.len() >= 3 && bytes[bytes.len() - 128..].starts_with(b"TAG") {
        has_tags = true;
    }

    const MPEG1_L3_KBPS: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const MPEG2_L3_KBPS: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

    let mut dur: Option<f64> = None;
    if scan_start + 4 <= bytes.len() {
        for i in scan_start..(bytes.len() - 3) {
            if bytes[i] == 0xFF && (bytes[i + 1] & 0xE0) == 0xE0 {
                let ver = (bytes[i + 1] >> 3) & 0x03;
                let layer = (bytes[i + 1] >> 1) & 0x03;
                let bitrate_idx = ((bytes[i + 2] >> 4) & 0x0F) as usize;
                let sr_idx = ((bytes[i + 2] >> 2) & 0x03) as usize;
                if ver != 1 && layer == 1 && (1..=14).contains(&bitrate_idx) && sr_idx <= 2 {
                    let kbps = if ver == 3 {
                        MPEG1_L3_KBPS[bitrate_idx]
                    } else {
                        MPEG2_L3_KBPS[bitrate_idx]
                    };
                    if kbps > 0 {
                        let audio_bytes = uncompressed_size.saturating_sub(scan_start as u64);
                        dur = Some((audio_bytes as f64 * 8.0) / (kbps as f64 * 1000.0));
                        break;
                    }
                }
            }
        }
    }

    (dur, has_tags)
}

fn peek_flac_info(bytes: &[u8]) -> (Option<f64>, bool) {
    if bytes.len() < 8 || &bytes[0..4] != b"fLaC" {
        return (None, false);
    }

    let mut pos = 4usize;
    let mut dur: Option<f64> = None;
    let mut has_tags = false;

    while pos + 4 <= bytes.len() {
        let header = bytes[pos];
        let is_last = (header & 0x80) != 0;
        let block_type = header & 0x7F;
        let block_len =
            ((bytes[pos + 1] as usize) << 16) | ((bytes[pos + 2] as usize) << 8) | (bytes[pos + 3] as usize);
        let payload_start = pos + 4;

        if block_type == 0 && block_len >= 18 && payload_start + 18 <= bytes.len() {
            // STREAMINFO bytes 10..18 hold sample_rate (20 bits), channels (3), bps (5), total_samples (36)
            let b = &bytes[payload_start + 10..payload_start + 18];
            let sample_rate = ((b[0] as u32) << 12) | ((b[1] as u32) << 4) | ((b[2] as u32) >> 4);
            let total_samples = (((b[3] as u64) & 0x0F) << 32)
                | ((b[4] as u64) << 24)
                | ((b[5] as u64) << 16)
                | ((b[6] as u64) << 8)
                | (b[7] as u64);
            if sample_rate > 0 && total_samples > 0 {
                dur = Some(total_samples as f64 / sample_rate as f64);
            }
        } else if block_type == 4 {
            // VORBIS_COMMENT block
            has_tags = true;
        }

        if is_last {
            break;
        }
        pos = match payload_start.checked_add(block_len) {
            Some(next) if next > pos => next,
            _ => break,
        };
    }

    (dur, has_tags)
}

fn peek_aiff_info(header: &[u8]) -> (Option<f64>, bool) {
    if header.len() < 12
        || &header[0..4] != b"FORM"
        || (&header[8..12] != b"AIFF" && &header[8..12] != b"AIFC")
    {
        return (None, false);
    }

    let mut pos = 12usize;
    let mut dur: Option<f64> = None;
    let mut has_tags = false;

    while pos + 8 <= header.len() {
        let id = &header[pos..pos + 4];
        let sz = u32::from_be_bytes([
            header[pos + 4],
            header[pos + 5],
            header[pos + 6],
            header[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;

        if id == b"COMM" && sz >= 18 && payload_start + 18 <= header.len() {
            let num_frames = u32::from_be_bytes([
                header[payload_start + 2],
                header[payload_start + 3],
                header[payload_start + 4],
                header[payload_start + 5],
            ]);
            if let Some(sr) = decode_ieee754_extended_80(&header[payload_start + 8..payload_start + 18]) {
                if sr > 0.0 && num_frames > 0 {
                    dur = Some(num_frames as f64 / sr);
                }
            }
        } else if ((id == b"ID3 " || id == b"id3 ") && sz > 10)
            || (matches!(id, b"NAME" | b"AUTH" | b"ANNO") && sz > 0)
        {
            has_tags = true;
        }

        let padded = sz.saturating_add(1) & !1;
        pos = match payload_start.checked_add(padded) {
            Some(next) if next > pos => next,
            _ => break,
        };
    }

    (dur, has_tags)
}

fn decode_ieee754_extended_80(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 10 {
        return None;
    }
    let exp_raw = (((bytes[0] as u16) & 0x7F) << 8) | (bytes[1] as u16);
    let mantissa = u64::from_be_bytes([
        bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8], bytes[9],
    ]);
    if exp_raw == 0 && mantissa == 0 {
        return Some(0.0);
    }
    if exp_raw == 0x7FFF {
        return None;
    }
    let exp = (exp_raw as i32) - 16383 - 63;
    Some((mantissa as f64) * 2.0f64.powi(exp))
}

fn peek_m4a_info(bytes: &[u8]) -> (Option<f64>, bool) {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return (None, false);
    }
    let has_tags = bytes.windows(4).any(|w| {
        matches!(
            w,
            b"\xa9gen" | b"\xa9ART" | b"\xa9nam" | b"gnre" | b"ilst"
        )
    });
    (None, has_tags)
}

fn is_short_sample_size(format: AudioFormat, uncompressed_size: u64) -> bool {
    match format {
        // ~47s of 16-bit 44.1kHz stereo PCM WAV/AIFF is ~8 MB
        AudioFormat::Wav | AudioFormat::Aiff => uncompressed_size < 8_000_000,
        // ~45-60s of lossless FLAC is ~4.5 MB
        AudioFormat::Flac => uncompressed_size < 4_500_000,
        // ~60s of 128 kbps MP3/M4A is ~960 KB
        AudioFormat::Mp3 | AudioFormat::M4a => uncompressed_size < 960_000,
    }
}

fn count_sequential_audio_files(audio_entries: &[ZipAudioEntry]) -> usize {
    // Group by (parent_folder, normalized_prefix) -> (distinct_numbers, entry_count)
    let mut groups: HashMap<(String, String), (HashSet<u32>, usize)> = HashMap::new();

    for entry in audio_entries {
        let stem = Path::new(&entry.file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if let Some((prefix, num)) = split_trailing_sequence_stem(stem) {
            let folder = entry
                .enclosed_path
                .parent()
                .map(|p| p.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let grp = groups.entry((folder, prefix)).or_default();
            grp.0.insert(num);
            grp.1 += 1;
        }
    }

    groups
        .into_values()
        .filter(|(nums, _)| nums.len() >= 2)
        .map(|(_, count)| count)
        .sum()
}

fn split_trailing_sequence_stem(stem: &str) -> Option<(String, u32)> {
    let trimmed = stem.trim();
    if trimmed.is_empty() {
        return None;
    }
    let split_idx = trimmed
        .rfind(|c: char| !c.is_ascii_digit())
        .map(|i| i + trimmed[i..].chars().next().map_or(0, char::len_utf8))
        .unwrap_or(0);
    let digits = &trimmed[split_idx..];
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    let prefix = trimmed[..split_idx]
        .trim_end_matches(['_', '-', ' ', '.'])
        .trim();
    let alpha_count = prefix.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if alpha_count < 2 {
        return None;
    }
    let num = digits.parse::<u32>().ok()?;
    Some((prefix.to_ascii_lowercase(), num))
}
