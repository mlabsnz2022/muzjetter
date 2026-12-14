use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Once;

use anyhow::{Context, Result};
use chrono::Utc;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::db::normalize_db_path;

pub const CURRENT_DISCLAIMER_VERSION: u32 = 1;
pub const CURRENT_TOUR_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AppTheme {
    #[default]
    StudioMidnight,
    AbletonSlate,
    DaytimeStudio,
    WarmPaper,
    CatppuccinMocha,
    NordBooth,
    TokyoNight,
    BoothNight,
}

impl AppTheme {
    pub const ALL: &'static [AppTheme] = &[
        Self::StudioMidnight,
        Self::AbletonSlate,
        Self::DaytimeStudio,
        Self::WarmPaper,
        Self::CatppuccinMocha,
        Self::NordBooth,
        Self::TokyoNight,
        Self::BoothNight,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::StudioMidnight => 0,
            Self::AbletonSlate => 1,
            Self::DaytimeStudio => 2,
            Self::WarmPaper => 3,
            Self::CatppuccinMocha => 4,
            Self::NordBooth => 5,
            Self::TokyoNight => 6,
            Self::BoothNight => 7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::StudioMidnight => "Studio Midnight",
            Self::AbletonSlate => "Ableton Slate",
            Self::DaytimeStudio => "Daytime Studio",
            Self::WarmPaper => "Warm Paper",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::NordBooth => "Nord Booth",
            Self::TokyoNight => "Tokyo Night",
            Self::BoothNight => "Booth Night",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::StudioMidnight => "Deep navy-slate & bright studio cyan (Default)",
            Self::AbletonSlate => "Mostly neutral gray with calm darker pastels",
            Self::DaytimeStudio => "Anti-glare cool light gray for bright rooms",
            Self::WarmPaper => "Daytime warm stone gray with low blue light",
            Self::CatppuccinMocha => "Velvety dark slate with balanced pastels",
            Self::NordBooth => "Arctic blue-gray with understated frost tones",
            Self::TokyoNight => "Deep indigo twilight with crisp club accents",
            Self::BoothNight => "Low-glare charcoal & warm amber/red night booth",
        }
    }

    pub fn is_light(self) -> bool {
        matches!(self, Self::DaytimeStudio | Self::WarmPaper)
    }
}

/// User-customizable accent color preset for default buttons, active filter tabs,
/// search borders, and hover/selection highlights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ButtonAccentPreset {
    #[default]
    ThemeDefault,
    SlateSilver,
    SkyBlue,
    IndigoViolet,
    Emerald,
    AmberGold,
    CoralOrange,
    RosePink,
    Custom,
}

impl ButtonAccentPreset {
    pub const ALL: &'static [Self] = &[
        Self::ThemeDefault,
        Self::SlateSilver,
        Self::SkyBlue,
        Self::IndigoViolet,
        Self::Emerald,
        Self::AmberGold,
        Self::CoralOrange,
        Self::RosePink,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ThemeDefault => "Theme Default",
            Self::SlateSilver => "Slate / Silver",
            Self::SkyBlue => "Sky Blue",
            Self::IndigoViolet => "Indigo",
            Self::Emerald => "Emerald",
            Self::AmberGold => "Amber",
            Self::CoralOrange => "Coral",
            Self::RosePink => "Rose",
            Self::Custom => "Custom",
        }
    }
}

fn default_custom_button_accent_rgb() -> [u8; 3] {
    [148, 163, 184]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OutputSwitchBehavior {
    #[default]
    AskEveryTime,
    SeparateLibraryPerFolder,
    KeepCurrentDatabase,
}

impl OutputSwitchBehavior {
    pub fn label(self) -> &'static str {
        match self {
            Self::AskEveryTime => "Ask me every time (Recommended)",
            Self::SeparateLibraryPerFolder => "Always use a separate database per Output Folder",
            Self::KeepCurrentDatabase => "Always keep current database & add to it",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LibraryMode {
    #[default]
    Organizer,
    InPlaceTagger,
}

impl LibraryMode {
    pub fn is_in_place(self) -> bool {
        self == Self::InPlaceTagger
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Organizer => "Organizer",
            Self::InPlaceTagger => "DJ Tag-Only",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryProfile {
    pub id: String,
    pub name: String,
    pub output_dir: PathBuf,
    pub db_file: String,
    pub watch_dir: Option<PathBuf>,
    pub last_used_at: String,
    #[serde(default)]
    pub mode: LibraryMode,
}

fn default_active_library_id() -> String {
    "default".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenreFamilyRule {
    pub name: String,
    pub keywords: Vec<String>,
}

/// Normalizes a genre name for matching: lowercases, replaces punctuation with spaces, and collapses whitespace.
pub fn normalize_genre_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

pub fn default_genre_families() -> Vec<GenreFamilyRule> {
    let defs: &[(&str, &[&str])] = &[
        (
            "Drum & Bass",
            &[
                "drum bass",
                "drum n bass",
                "drum and bass",
                "dnb",
                "jungle",
                "neurofunk",
                "liquid funk",
                "jump up",
                "liquid dnb",
            ],
        ),
        (
            "House",
            &[
                "house",
                "garage",
                "ukg",
                "2 step",
                "amapiano",
                "disco",
                "nu disco",
                "jackin",
                "balearic",
                "gqom",
                "techhouse",
                "deephouse",
                "afrohouse",
                "basshouse",
            ],
        ),
        (
            "Techno",
            &[
                "techno",
                "minimal",
                "deep tech",
                "latin tech",
                "tech",
                "hardcore",
                "hardstyle",
                "gabber",
                "acid",
                "ebm",
                "industrial",
                "schranz",
            ],
        ),
        (
            "Dub",
            &[
                "dubstep",
                "deepstep",
                "dub",
                "riddim",
                "brostep",
                "tearout",
                "reggae",
                "roots",
                "ska",
                "steppers",
                "halftime",
            ],
        ),
        (
            "Trance & Psy",
            &["trance", "psytrance", "psy", "goa", "uplifting", "progressive"],
        ),
        (
            "Bass & Breaks",
            &[
                "breakbeat",
                "breaks",
                "break",
                "bass",
                "uk bass",
                "bassline",
                "electro",
                "grime",
                "trap",
                "footwork",
                "juke",
                "baile",
                "jersey club",
            ],
        ),
        (
            "Hip-Hop & Urban",
            &[
                "hip hop",
                "hiphop",
                "rap",
                "r b",
                "rnb",
                "soul",
                "funk",
                "afrobeats",
                "dancehall",
                "reggaeton",
                "latin",
                "boom bap",
            ],
        ),
        (
            "Pop & Electronic",
            &[
                "pop",
                "synthpop",
                "synthwave",
                "synth",
                "electronica",
                "ambient",
                "downtempo",
                "chillout",
                "chillwave",
                "vaporwave",
                "lo fi",
                "lofi",
                "trip hop",
                "idm",
                "edm",
                "indie",
                "rock",
                "jazz",
                "classical",
            ],
        ),
    ];

    defs.iter()
        .map(|(name, kws)| GenreFamilyRule {
            name: (*name).to_string(),
            keywords: kws.iter().map(|k| (*k).to_string()).collect(),
        })
        .collect()
}

fn default_true() -> bool {
    true
}

fn default_list_text_size() -> f32 {
    13.0
}

fn default_needle_drop_percent() -> u8 {
    25
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AmbiguousZipPolicy {
    #[default]
    AskBeforeExtracting,
    DefaultToSamplePack,
    AutoBestGuess,
}

impl AmbiguousZipPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::AskBeforeExtracting => "Ask me before extracting (Recommended)",
            Self::DefaultToSamplePack => "Default to Sample Pack (Safe)",
            Self::AutoBestGuess => "Auto-guess best match",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DuplicateGenreImportPolicy {
    #[default]
    AutoMergeTwinsQueueFuzzy,
    AlwaysQueueForReview,
    Off,
}

impl DuplicateGenreImportPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::AutoMergeTwinsQueueFuzzy => {
                "Auto-merge punctuation twins, queue fuzzy matches for review (Recommended)"
            }
            Self::AlwaysQueueForReview => {
                "Always queue similar genre folders for review (never auto-merge on import)"
            }
            Self::Off => "Off (keep exact normalized tag folder names)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::AutoMergeTwinsQueueFuzzy => {
                "Routes punctuation/case twins straight into your existing folder automatically, while queuing looser fuzzy matches for non-blocking review on Dashboard."
            }
            Self::AlwaysQueueForReview => {
                "Never auto-merges during import; flags all punctuation twins and fuzzy matches in the Dashboard Similar Genres review modal."
            }
            Self::Off => {
                "Creates folders directly from normalized tag names without matching existing library folders."
            }
        }
    }
}

/// Duplicate detection strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DedupeMode {
    /// Check exact Size + BLAKE3 hash first, then match tag-invariant audio fingerprint.
    #[default]
    ExactAndAudioFingerprint,
    /// Match exact byte size first, then verify identical content with BLAKE3.
    SizeAndBlake3,
    /// Route any file with an identical byte size to DUPES.
    StrictSizeOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LibraryColumn {
    Genre,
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
    Actions,
}

impl LibraryColumn {
    pub const ALL: &'static [LibraryColumn] = &[
        Self::Genre,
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
        Self::Actions,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Genre => "Genre",
            Self::Bpm => "BPM",
            Self::Key => "Key",
            Self::Duration => "Duration",
            Self::Format => "Format",
            Self::Album => "Album",
            Self::Comment => "Comment",
            Self::Folder => "Folder",
            Self::Source => "Source",
            Self::Size => "Size",
            Self::DateAdded => "Date Added",
            Self::Status => "Status",
            Self::Actions => "Actions",
        }
    }

    pub fn bit(self) -> u32 {
        match self {
            Self::Genre => 1 << 0,
            Self::Bpm => 1 << 1,
            Self::Duration => 1 << 2,
            Self::Format => 1 << 3,
            Self::Album => 1 << 4,
            Self::Source => 1 << 5,
            Self::Size => 1 << 6,
            Self::DateAdded => 1 << 7,
            Self::Status => 1 << 8,
            Self::Actions => 1 << 9,
            Self::Key => 1 << 10,
            Self::Comment => 1 << 11,
            Self::Folder => 1 << 12,
        }
    }
}

/// Optional metadata columns from the Library that can also be shown in Re-genre Lab & AI Detector.
pub const EXTRA_METADATA_COLUMNS: &[LibraryColumn] = &[
    LibraryColumn::Bpm,
    LibraryColumn::Key,
    LibraryColumn::Duration,
    LibraryColumn::Format,
    LibraryColumn::Album,
    LibraryColumn::Comment,
    LibraryColumn::Folder,
    LibraryColumn::Source,
    LibraryColumn::Size,
    LibraryColumn::DateAdded,
    LibraryColumn::Status,
];

pub fn default_library_visible_columns() -> Vec<LibraryColumn> {
    vec![
        LibraryColumn::Genre,
        LibraryColumn::Bpm,
        LibraryColumn::Duration,
        LibraryColumn::Source,
        LibraryColumn::Size,
        LibraryColumn::Status,
        LibraryColumn::Actions,
    ]
}

impl DedupeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ExactAndAudioFingerprint => "Exact + Audio Fingerprint",
            Self::SizeAndBlake3 => "Size + BLAKE3 Only",
            Self::StrictSizeOnly => "Strict Size-Only",
        }
    }
}

/// Persistent user configuration stored in `%APPDATA%\PREP\config\config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub watch_dir: Option<PathBuf>,
    pub output_dir: Option<PathBuf>,
    pub auto_scan_enabled: bool,
    pub scan_interval_secs: u64,
    pub instant_watch_enabled: bool,
    pub auto_watch_catchup_scan: bool,
    pub stability_delay_secs: u64,
    pub dry_run: bool,
    pub dedupe_mode: DedupeMode,
    #[serde(default = "default_true")]
    pub dedupe_protect_mix_variants: bool,
    #[serde(default = "default_true")]
    pub dedupe_prefer_higher_quality: bool,
    #[serde(default = "default_true")]
    pub dedupe_require_name_match: bool,
    pub delete_to_recycle_bin: bool,
    pub hide_loops_in_library: bool,
    pub copy_instead_of_move: bool,
    pub pack_and_app_mode: bool,
    pub ambiguous_zip_policy: AmbiguousZipPolicy,
    pub custom_sample_pack_keywords: Vec<String>,
    pub output_switch_behavior: OutputSwitchBehavior,
    pub remember_watch_dir_per_library: bool,
    #[serde(default)]
    pub library_mode: LibraryMode,
    #[serde(default = "default_active_library_id")]
    pub active_library_id: String,
    pub library_profiles: Vec<LibraryProfile>,
    pub disclaimer_accepted_version: u32,
    #[serde(default)]
    pub tour_completed_version: u32,
    #[serde(default)]
    pub onnx_setup_prompt_dismissed: bool,
    #[serde(default = "default_true")]
    pub check_updates_on_startup: bool,
    #[serde(default)]
    pub skipped_update_version: Option<String>,
    pub acknowledged_watch_dirs: Vec<String>,
    pub low_disk_warn_gb: f64,
    pub low_disk_critical_gb: f64,
    pub audio_output_device: Option<String>,
    pub audio_volume: f32,
    pub pinned_genre_pills: Vec<String>,
    pub group_genres_by_family: bool,
    pub auto_play_on_nav: bool,
    #[serde(default)]
    pub continuous_autoplay: bool,
    #[serde(default = "default_true")]
    pub regene_auto_advance_play: bool,
    #[serde(default = "default_true")]
    pub auto_play_next_on_delete: bool,
    pub needle_drop_preview: bool,
    #[serde(default = "default_true")]
    pub sonic_map_needle_drop: bool,
    #[serde(default = "default_needle_drop_percent")]
    pub needle_drop_percent: u8,
    pub recent_assigned_genres: Vec<String>,
    #[serde(default)]
    pub regene_quick_genre_pills: Vec<String>,
    #[serde(default)]
    pub regene_show_all_library_tracks: bool,
    #[serde(default)]
    pub last_approved_regene_genre: Option<String>,
    #[serde(default = "default_library_visible_columns")]
    pub library_visible_columns: Vec<LibraryColumn>,
    #[serde(default)]
    pub regene_extra_columns: Vec<LibraryColumn>,
    #[serde(default)]
    pub ai_extra_columns: Vec<LibraryColumn>,
    pub playlist_panel_open: bool,
    #[serde(default)]
    pub set_builder_show_playlists: bool,
    #[serde(default = "default_true")]
    pub playlist_export_prefix_numbers: bool,
    #[serde(default = "default_true")]
    pub playlist_export_write_m3u8: bool,
    pub playlist_last_export_dir: Option<PathBuf>,
    #[serde(default)]
    pub theme: AppTheme,
    #[serde(default)]
    pub button_accent_preset: ButtonAccentPreset,
    #[serde(default = "default_custom_button_accent_rgb")]
    pub custom_button_accent_rgb: [u8; 3],
    #[serde(default = "default_true")]
    pub show_tooltips: bool,
    #[serde(default = "default_list_text_size")]
    pub list_text_size: f32,
    #[serde(default)]
    pub center_nav_tabs: bool,
    #[serde(default)]
    pub duplicate_genre_import_policy: DuplicateGenreImportPolicy,
    #[serde(default = "default_true")]
    pub merge_genre_writes_tags: bool,
    #[serde(default)]
    pub ignored_similar_genre_pairs: Vec<String>,
    pub genre_aliases: BTreeMap<String, String>,
    #[serde(default = "default_genre_families")]
    pub genre_families: Vec<GenreFamilyRule>,
    #[serde(default)]
    pub genre_family_overrides: BTreeMap<String, String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            watch_dir: None,
            output_dir: None,
            auto_scan_enabled: false,
            scan_interval_secs: 300,
            instant_watch_enabled: false,
            auto_watch_catchup_scan: true,
            stability_delay_secs: 5,
            dry_run: false,
            dedupe_mode: DedupeMode::ExactAndAudioFingerprint,
            dedupe_protect_mix_variants: true,
            dedupe_prefer_higher_quality: true,
            dedupe_require_name_match: true,
            delete_to_recycle_bin: true,
            hide_loops_in_library: false,
            copy_instead_of_move: false,
            pack_and_app_mode: false,
            ambiguous_zip_policy: AmbiguousZipPolicy::AskBeforeExtracting,
            custom_sample_pack_keywords: Vec::new(),
            output_switch_behavior: OutputSwitchBehavior::AskEveryTime,
            remember_watch_dir_per_library: false,
            library_mode: LibraryMode::Organizer,
            active_library_id: default_active_library_id(),
            library_profiles: Vec::new(),
            disclaimer_accepted_version: 0,
            tour_completed_version: 0,
            onnx_setup_prompt_dismissed: false,
            check_updates_on_startup: true,
            skipped_update_version: None,
            acknowledged_watch_dirs: Vec::new(),
            low_disk_warn_gb: 10.0,
            low_disk_critical_gb: 2.0,
            audio_output_device: None,
            audio_volume: 0.85,
            pinned_genre_pills: Vec::new(),
            group_genres_by_family: false,
            auto_play_on_nav: false,
            continuous_autoplay: false,
            regene_auto_advance_play: true,
            auto_play_next_on_delete: true,
            needle_drop_preview: false,
            sonic_map_needle_drop: true,
            needle_drop_percent: default_needle_drop_percent(),
            recent_assigned_genres: Vec::new(),
            regene_quick_genre_pills: Vec::new(),
            regene_show_all_library_tracks: false,
            last_approved_regene_genre: None,
            library_visible_columns: default_library_visible_columns(),
            regene_extra_columns: Vec::new(),
            ai_extra_columns: Vec::new(),
            playlist_panel_open: false,
            set_builder_show_playlists: false,
            playlist_export_prefix_numbers: true,
            playlist_export_write_m3u8: true,
            playlist_last_export_dir: None,
            theme: AppTheme::default(),
            button_accent_preset: ButtonAccentPreset::default(),
            custom_button_accent_rgb: default_custom_button_accent_rgb(),
            show_tooltips: true,
            list_text_size: default_list_text_size(),
            center_nav_tabs: false,
            duplicate_genre_import_policy: DuplicateGenreImportPolicy::default(),
            merge_genre_writes_tags: true,
            ignored_similar_genre_pairs: Vec::new(),
            genre_aliases: default_genre_aliases(),
            genre_families: default_genre_families(),
            genre_family_overrides: BTreeMap::new(),
        }
    }
}

/// Default genre alias map (lowercase key -> canonical folder name).
pub fn default_genre_aliases() -> BTreeMap<String, String> {
    let pairs = [
        ("dnb", "Drum & Bass"),
        ("d&b", "Drum & Bass"),
        ("drum and bass", "Drum & Bass"),
        ("drum n bass", "Drum & Bass"),
        ("drum'n'bass", "Drum & Bass"),
        ("drumnbass", "Drum & Bass"),
        ("drum & bass", "Drum & Bass"),
        ("jungle / drum & bass", "Drum & Bass"),
        ("hip hop", "Hip-Hop"),
        ("hiphop", "Hip-Hop"),
        ("hip-hop", "Hip-Hop"),
        ("hip hop / rap", "Hip-Hop"),
        ("rap", "Hip-Hop"),
        ("rnb", "R&B"),
        ("r&b", "R&B"),
        ("rhythm and blues", "R&B"),
        ("ukg", "UK Garage"),
        ("uk garage", "UK Garage"),
        ("2-step", "UK Garage"),
        ("lofi", "Lo-Fi"),
        ("lo-fi", "Lo-Fi"),
        ("lo fi", "Lo-Fi"),
        ("psy", "Psytrance"),
        ("psy-trance", "Psytrance"),
        ("psytrance", "Psytrance"),
        ("techhouse", "Tech House"),
        ("tech-house", "Tech House"),
        ("deephouse", "Deep House"),
        ("deep-house", "Deep House"),
        ("basshouse", "Bass House"),
        ("afrohouse", "Afro House"),
        ("edm", "EDM"),
        ("synth-pop", "Synthpop"),
        ("synthwave", "Synthwave"),
        ("idm", "IDM"),
        ("ebm", "EBM"),
        ("hardstyle", "Hardstyle"),
        ("dubstep", "Dubstep"),
        ("trap", "Trap"),
        ("minimal / deep tech", "Minimal Deep Tech"),
        ("minimal/deep tech", "Minimal Deep Tech"),
        ("minimal - deep tech", "Minimal Deep Tech"),
        ("techno (raw / deep / hypnotic)", "Techno (Raw Deep Hypnotic)"),
        ("techno (raw . deep / hypnotic)", "Techno (Raw Deep Hypnotic)"),
        ("techno (peak time / driving)", "Techno (Peak Time Driving)"),
    ];

    pairs
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

impl AppConfig {
    /// Returns the base data directory for PREP (`%APPDATA%\PREP\config` on Windows),
    /// migrating existing state from legacy `MuzJetter` or `MuzJetter2` once if empty.
    pub fn data_dir() -> PathBuf {
        static MIGRATE_ONCE: Once = Once::new();
        if let Some(proj) = ProjectDirs::from("", "", "PREP") {
            let new_dir = proj.config_dir().to_path_buf();
            MIGRATE_ONCE.call_once(|| {
                let mut migrated = false;
                if let Some(prev_proj) = ProjectDirs::from("", "", "MuzJetter") {
                    migrated =
                        migrate_dir_if_empty(prev_proj.config_dir(), &new_dir).unwrap_or(false);
                }
                if !migrated {
                    if let Some(legacy_proj) = ProjectDirs::from("", "", "MuzJetter2") {
                        let _ = migrate_dir_if_empty(legacy_proj.config_dir(), &new_dir);
                    }
                }
            });
            new_dir
        } else {
            PathBuf::from(".")
        }
    }

    pub fn config_path() -> PathBuf {
        Self::data_dir().join("config.toml")
    }

    pub fn db_path() -> PathBuf {
        Self::data_dir().join("catalog.db")
    }

    pub fn db_path_for_profile(profile: &LibraryProfile) -> PathBuf {
        Self::data_dir().join(&profile.db_file)
    }

    /// Returns the active library's SQLite path (defaults to `catalog.db`).
    pub fn active_db_path(&self) -> PathBuf {
        if let Some(p) = self
            .library_profiles
            .iter()
            .find(|p| p.id == self.active_library_id)
        {
            Self::db_path_for_profile(p)
        } else {
            Self::db_path()
        }
    }

    pub fn is_in_place_mode(&self) -> bool {
        self.library_mode.is_in_place()
    }

    /// Ensures the current `output_dir` is registered as the default `"default"` library profile
    /// when `library_profiles` is still empty.
    pub fn ensure_default_library_profile(&mut self) {
        if self.active_library_id.is_empty() {
            self.active_library_id = default_active_library_id();
        }
        if self.library_profiles.is_empty() {
            if let Some(ref out_dir) = self.output_dir {
                let name = folder_display_name(out_dir, "Default Library");
                self.library_profiles.push(LibraryProfile {
                    id: default_active_library_id(),
                    name,
                    output_dir: out_dir.clone(),
                    db_file: "catalog.db".to_string(),
                    watch_dir: self.watch_dir.clone(),
                    last_used_at: Utc::now().to_rfc3339(),
                    mode: self.library_mode,
                });
            }
        }
    }

    pub fn most_recent_profile_with_mode(&self, mode: LibraryMode) -> Option<&LibraryProfile> {
        self.library_profiles
            .iter()
            .filter(|p| p.mode == mode)
            .max_by(|a, b| a.last_used_at.cmp(&b.last_used_at))
    }

    pub fn find_profile_by_output_dir(&self, dir: &Path) -> Option<&LibraryProfile> {
        let target = normalize_db_path(dir);
        self.library_profiles
            .iter()
            .find(|p| normalize_db_path(&p.output_dir) == target)
    }

    pub fn make_library_db_rel_path(output_dir: &Path) -> String {
        let norm = normalize_db_path(output_dir);
        let hash_hex = blake3::hash(norm.as_bytes()).to_hex().to_string();
        let short_hash = &hash_hex[..8];
        let raw_name = folder_display_name(output_dir, "library");
        let slug: String = raw_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let trimmed = slug.trim_matches('_');
        let clean_slug = if trimmed.is_empty() { "library" } else { trimmed };
        format!("libraries/{clean_slug}_{short_hash}.db")
    }

    /// Creates or activates a library profile for `output_dir` in `Organizer` mode.
    pub fn activate_profile_for_output_dir(&mut self, output_dir: &Path) -> LibraryProfile {
        self.activate_profile_for_output_dir_with_mode(output_dir, LibraryMode::Organizer)
    }

    /// Creates or activates a library profile for `output_dir` with explicit `LibraryMode`.
    pub fn activate_profile_for_output_dir_with_mode(
        &mut self,
        output_dir: &Path,
        mode: LibraryMode,
    ) -> LibraryProfile {
        self.ensure_default_library_profile();

        if self.remember_watch_dir_per_library {
            if let Some(cur) = self
                .library_profiles
                .iter_mut()
                .find(|p| p.id == self.active_library_id)
            {
                cur.watch_dir = self.watch_dir.clone();
            }
        }

        let target_norm = normalize_db_path(output_dir);
        if let Some(existing) = self
            .library_profiles
            .iter_mut()
            .find(|p| normalize_db_path(&p.output_dir) == target_norm)
        {
            existing.last_used_at = Utc::now().to_rfc3339();
            existing.mode = mode;
            let cloned = existing.clone();
            self.active_library_id = cloned.id.clone();
            self.output_dir = Some(cloned.output_dir.clone());
            self.library_mode = cloned.mode;
            if self.remember_watch_dir_per_library {
                if let Some(ref remembered_w) = cloned.watch_dir {
                    self.watch_dir = Some(remembered_w.clone());
                }
            }
            return cloned;
        }

        let norm_hash = blake3::hash(target_norm.as_bytes()).to_hex().to_string();
        let id = format!("lib_{}", &norm_hash[..8]);
        let db_file = if self.library_profiles.is_empty() {
            "catalog.db".to_string()
        } else {
            Self::make_library_db_rel_path(output_dir)
        };
        let profile = LibraryProfile {
            id: id.clone(),
            name: folder_display_name(output_dir, "Library"),
            output_dir: output_dir.to_path_buf(),
            db_file,
            watch_dir: if self.remember_watch_dir_per_library {
                self.watch_dir.clone()
            } else {
                None
            },
            last_used_at: Utc::now().to_rfc3339(),
            mode,
        };
        self.library_profiles.push(profile.clone());
        self.active_library_id = id;
        self.output_dir = Some(output_dir.to_path_buf());
        self.library_mode = mode;
        profile
    }

    /// Activates an existing remembered profile by ID and restores its saved `LibraryMode`.
    pub fn activate_profile_by_id(&mut self, profile_id: &str) -> Option<LibraryProfile> {
        self.ensure_default_library_profile();

        if self.remember_watch_dir_per_library {
            if let Some(cur) = self
                .library_profiles
                .iter_mut()
                .find(|p| p.id == self.active_library_id)
            {
                cur.watch_dir = self.watch_dir.clone();
            }
        }

        let existing = self
            .library_profiles
            .iter_mut()
            .find(|p| p.id == profile_id)?;
        existing.last_used_at = Utc::now().to_rfc3339();
        let cloned = existing.clone();
        self.active_library_id = cloned.id.clone();
        self.output_dir = Some(cloned.output_dir.clone());
        self.library_mode = cloned.mode;
        if self.remember_watch_dir_per_library {
            if let Some(ref remembered_w) = cloned.watch_dir {
                self.watch_dir = Some(remembered_w.clone());
            }
        }
        Some(cloned)
    }

    pub fn record_recent_genre(&mut self, genre: &str) {
        let trimmed = genre.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("UNKNOWN")
            || trimmed.eq_ignore_ascii_case("DUPES")
        {
            return;
        }
        self.recent_assigned_genres
            .retain(|g| !g.eq_ignore_ascii_case(trimmed));
        self.recent_assigned_genres.insert(0, trimmed.to_string());
        self.recent_assigned_genres.truncate(6);
    }

    pub fn is_library_column_visible(&self, col: LibraryColumn) -> bool {
        self.library_visible_columns.contains(&col)
    }

    pub fn set_library_column_visible(&mut self, col: LibraryColumn, visible: bool) {
        if visible {
            if !self.library_visible_columns.contains(&col) {
                self.library_visible_columns.push(col);
            }
        } else {
            self.library_visible_columns.retain(|&c| c != col);
        }
        self.library_visible_columns = self.visible_library_columns();
    }

    pub fn visible_library_columns(&self) -> Vec<LibraryColumn> {
        LibraryColumn::ALL
            .iter()
            .copied()
            .filter(|c| self.library_visible_columns.contains(c))
            .collect()
    }

    pub fn reset_library_columns_to_default(&mut self) {
        self.library_visible_columns = default_library_visible_columns();
    }

    pub fn is_regene_extra_column_visible(&self, col: LibraryColumn) -> bool {
        self.regene_extra_columns.contains(&col)
    }

    pub fn set_regene_extra_column_visible(&mut self, col: LibraryColumn, visible: bool) {
        set_extra_column(&mut self.regene_extra_columns, col, visible);
    }

    pub fn visible_regene_extra_columns(&self) -> Vec<LibraryColumn> {
        filter_extra_columns(&self.regene_extra_columns)
    }

    pub fn reset_regene_extra_columns(&mut self) {
        self.regene_extra_columns.clear();
    }

    pub fn show_all_regene_extra_columns(&mut self) {
        self.regene_extra_columns = EXTRA_METADATA_COLUMNS.to_vec();
    }

    pub fn is_ai_extra_column_visible(&self, col: LibraryColumn) -> bool {
        self.ai_extra_columns.contains(&col)
    }

    pub fn set_ai_extra_column_visible(&mut self, col: LibraryColumn, visible: bool) {
        set_extra_column(&mut self.ai_extra_columns, col, visible);
    }

    pub fn visible_ai_extra_columns(&self) -> Vec<LibraryColumn> {
        filter_extra_columns(&self.ai_extra_columns)
    }

    pub fn reset_ai_extra_columns(&mut self) {
        self.ai_extra_columns.clear();
    }

    pub fn show_all_ai_extra_columns(&mut self) {
        self.ai_extra_columns = EXTRA_METADATA_COLUMNS.to_vec();
    }

    pub fn set_genre_family_override(&mut self, genre: &str, family_name: &str) {
        let key = normalize_genre_key(genre);
        let fam = family_name.trim();
        if key.is_empty() || fam.is_empty() {
            return;
        }
        self.genre_family_overrides.insert(key, fam.to_string());
    }

    pub fn clear_genre_family_override(&mut self, genre: &str) -> bool {
        let key = normalize_genre_key(genre);
        self.genre_family_overrides.remove(&key).is_some()
    }

    pub fn has_genre_family_override(&self, genre: &str) -> bool {
        let key = normalize_genre_key(genre);
        !key.is_empty() && self.genre_family_overrides.contains_key(&key)
    }

    pub fn add_genre_family(&mut self, name: &str, keywords: Vec<String>) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("Other")
            || trimmed.eq_ignore_ascii_case("Special / Holding")
        {
            return false;
        }
        if self
            .genre_families
            .iter()
            .any(|f| f.name.eq_ignore_ascii_case(trimmed))
        {
            return false;
        }
        let clean_kws: Vec<String> = keywords
            .into_iter()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .collect();
        self.genre_families.push(GenreFamilyRule {
            name: trimmed.to_string(),
            keywords: clean_kws,
        });
        true
    }

    pub fn rename_genre_family(&mut self, old_name: &str, new_name: &str) -> bool {
        let old_trimmed = old_name.trim();
        let new_trimmed = new_name.trim();
        if old_trimmed.is_empty()
            || new_trimmed.is_empty()
            || new_trimmed.eq_ignore_ascii_case("Other")
            || new_trimmed.eq_ignore_ascii_case("Special / Holding")
        {
            return false;
        }
        let Some(idx) = self
            .genre_families
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(old_trimmed))
        else {
            return false;
        };
        if !old_trimmed.eq_ignore_ascii_case(new_trimmed)
            && self
                .genre_families
                .iter()
                .any(|f| f.name.eq_ignore_ascii_case(new_trimmed))
        {
            return false;
        }
        self.genre_families[idx].name = new_trimmed.to_string();
        for target in self.genre_family_overrides.values_mut() {
            if target.eq_ignore_ascii_case(old_trimmed) {
                *target = new_trimmed.to_string();
            }
        }
        true
    }

    pub fn delete_genre_family(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        let before = self.genre_families.len();
        self.genre_families
            .retain(|f| !f.name.eq_ignore_ascii_case(trimmed));
        self.genre_family_overrides
            .retain(|_, v| !v.eq_ignore_ascii_case(trimmed));
        self.genre_families.len() != before
    }

    pub fn move_genre_family(&mut self, name: &str, delta: isize) -> bool {
        let trimmed = name.trim();
        let Some(idx) = self
            .genre_families
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(trimmed))
        else {
            return false;
        };
        let target_idx = idx as isize + delta;
        if target_idx < 0 || target_idx >= self.genre_families.len() as isize {
            return false;
        }
        self.genre_families.swap(idx, target_idx as usize);
        true
    }

    pub fn reset_genre_families_to_defaults(&mut self) {
        self.genre_families = default_genre_families();
        self.genre_family_overrides.clear();
    }

    pub fn ignore_similar_genre_pair(&mut self, a: &str, b: &str) -> bool {
        let key = crate::genre::genre_pair_key(a, b);
        if key.is_empty() || self.ignored_similar_genre_pairs.contains(&key) {
            return false;
        }
        self.ignored_similar_genre_pairs.push(key);
        true
    }

    pub fn is_similar_genre_pair_ignored(&self, a: &str, b: &str) -> bool {
        let key = crate::genre::genre_pair_key(a, b);
        !key.is_empty() && self.ignored_similar_genre_pairs.contains(&key)
    }

    pub fn clear_ignored_similar_genre_pairs(&mut self) -> bool {
        if self.ignored_similar_genre_pairs.is_empty() {
            return false;
        }
        self.ignored_similar_genre_pairs.clear();
        true
    }

    /// Loads config from disk or writes and returns defaults if missing.
    pub fn load() -> Result<Self> {
        let path = Self::config_path();
        if !path.exists() {
            let cfg = Self::default();
            let _ = cfg.save();
            return Ok(cfg);
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("Failed to read config from {}", path.display()))?;
        let mut cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("Failed to parse config at {}", path.display()))?;
        if cfg.genre_aliases.is_empty() {
            cfg.genre_aliases = default_genre_aliases();
        }
        if cfg.genre_families.is_empty() {
            cfg.genre_families = default_genre_families();
        }
        if cfg.scan_interval_secs > 0 && cfg.scan_interval_secs < 10 {
            cfg.scan_interval_secs = 10;
        }
        if cfg.low_disk_critical_gb < 0.2 {
            cfg.low_disk_critical_gb = 0.2;
        }
        if cfg.low_disk_warn_gb < cfg.low_disk_critical_gb {
            cfg.low_disk_warn_gb = cfg.low_disk_critical_gb + 1.0;
        }
        if !cfg.list_text_size.is_finite() {
            cfg.list_text_size = default_list_text_size();
        } else {
            cfg.list_text_size = cfg.list_text_size.clamp(10.0, 20.0);
        }
        cfg.needle_drop_percent = cfg.needle_drop_percent.clamp(5, 80);
        Ok(cfg)
    }

    /// Saves config to `%APPDATA%\PREP\config\config.toml`.
    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create config dir {}", parent.display()))?;
        }
        let serialized = toml::to_string_pretty(self).context("Failed to serialize config")?;
        fs::write(&path, serialized)
            .with_context(|| format!("Failed to write config to {}", path.display()))?;
        Ok(())
    }
}

/// Copies files and subdirectories from `legacy_dir` into `new_dir` once if `legacy_dir` exists
/// and `new_dir` does not already contain `config.toml` or `catalog.db`.
/// Never overwrites existing files in `new_dir` and never deletes `legacy_dir`.
fn migrate_dir_if_empty(legacy_dir: &Path, new_dir: &Path) -> Result<bool> {
    if !legacy_dir.is_dir() || legacy_dir == new_dir {
        return Ok(false);
    }
    if new_dir.join("config.toml").exists() || new_dir.join("catalog.db").exists() {
        return Ok(false);
    }
    copy_dir_non_destructive(legacy_dir, new_dir)?;
    Ok(true)
}

fn copy_dir_non_destructive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_non_destructive(&src_path, &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn folder_display_name(path: &Path, fallback: &str) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| fallback.to_string())
}

fn filter_extra_columns(stored: &[LibraryColumn]) -> Vec<LibraryColumn> {
    EXTRA_METADATA_COLUMNS
        .iter()
        .copied()
        .filter(|c| stored.contains(c))
        .collect()
}

fn set_extra_column(stored: &mut Vec<LibraryColumn>, col: LibraryColumn, visible: bool) {
    if !EXTRA_METADATA_COLUMNS.contains(&col) {
        return;
    }
    if visible {
        if !stored.contains(&col) {
            stored.push(col);
        }
    } else {
        stored.retain(|&c| c != col);
    }
    *stored = filter_extra_columns(stored);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_dir_copies_legacy_files_and_models_when_dest_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("MuzJetter2").join("config");
        let new_dir = tmp.path().join("MuzJetter").join("config");

        fs::create_dir_all(legacy.join("models")).unwrap();
        fs::write(legacy.join("config.toml"), "dry_run = true\n").unwrap();
        fs::write(legacy.join("catalog.db"), b"sqlite-bytes").unwrap();
        fs::write(legacy.join("models").join("model.onnx"), b"onnx-bytes").unwrap();

        let migrated = migrate_dir_if_empty(&legacy, &new_dir).unwrap();
        assert!(migrated);
        assert_eq!(
            fs::read_to_string(new_dir.join("config.toml")).unwrap(),
            "dry_run = true\n"
        );
        assert_eq!(
            fs::read(new_dir.join("catalog.db")).unwrap(),
            b"sqlite-bytes"
        );
        assert_eq!(
            fs::read(new_dir.join("models").join("model.onnx")).unwrap(),
            b"onnx-bytes"
        );
        // Legacy files stay intact
        assert!(legacy.join("config.toml").exists());
    }

    #[test]
    fn migrate_dir_skips_when_dest_already_initialized() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("MuzJetter2").join("config");
        let new_dir = tmp.path().join("MuzJetter").join("config");

        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&new_dir).unwrap();
        fs::write(legacy.join("config.toml"), "dry_run = true\n").unwrap();
        fs::write(legacy.join("catalog.db"), b"legacy-db").unwrap();
        fs::write(new_dir.join("config.toml"), "dry_run = false\n").unwrap();

        let migrated = migrate_dir_if_empty(&legacy, &new_dir).unwrap();
        assert!(!migrated);
        assert_eq!(
            fs::read_to_string(new_dir.join("config.toml")).unwrap(),
            "dry_run = false\n"
        );
        assert!(!new_dir.join("catalog.db").exists());
    }

    #[test]
    fn migrate_dir_prefers_muzjetter_over_muzjetter2_into_prep() {
        let tmp = tempfile::tempdir().unwrap();
        let prev = tmp.path().join("MuzJetter").join("config");
        let older = tmp.path().join("MuzJetter2").join("config");
        let prep_dir = tmp.path().join("PREP").join("config");

        fs::create_dir_all(&prev).unwrap();
        fs::create_dir_all(&older).unwrap();
        fs::write(prev.join("catalog.db"), b"latest-muzjetter-db").unwrap();
        fs::write(older.join("catalog.db"), b"old-muzjetter2-db").unwrap();

        assert!(migrate_dir_if_empty(&prev, &prep_dir).unwrap());
        assert!(!migrate_dir_if_empty(&older, &prep_dir).unwrap());
        assert_eq!(
            fs::read(prep_dir.join("catalog.db")).unwrap(),
            b"latest-muzjetter-db"
        );
    }

    #[test]
    fn onnx_setup_and_update_config_defaults_and_legacy_toml_deserialize() {
        let def = AppConfig::default();
        assert!(!def.onnx_setup_prompt_dismissed);
        assert!(def.check_updates_on_startup);
        assert!(def.skipped_update_version.is_none());
        assert_eq!(def.theme, AppTheme::StudioMidnight);

        // Older config files missing the new keys should deserialize with safe defaults.
        let legacy_toml = r#"
            auto_scan_enabled = false
            scan_interval_secs = 300
            instant_watch_enabled = false
            auto_watch_catchup_scan = true
            stability_delay_secs = 5
            dry_run = false
            dedupe_mode = "SizeAndBlake3"
            delete_to_recycle_bin = true
            hide_loops_in_library = false
            copy_instead_of_move = false
            pack_and_app_mode = false
            ambiguous_zip_policy = "AskBeforeExtracting"
            custom_sample_pack_keywords = []
            output_switch_behavior = "AskEveryTime"
            remember_watch_dir_per_library = false
            library_profiles = []
            disclaimer_accepted_version = 1
            acknowledged_watch_dirs = []
            low_disk_warn_gb = 10.0
            low_disk_critical_gb = 2.0
            audio_volume = 0.85
            pinned_genre_pills = []
            group_genres_by_family = false
            auto_play_on_nav = false
            needle_drop_preview = false
            recent_assigned_genres = []
            playlist_panel_open = false
            genre_aliases = {}
        "#;
        let parsed: AppConfig = toml::from_str(legacy_toml).unwrap();
        assert!(!parsed.onnx_setup_prompt_dismissed);
        assert!(parsed.check_updates_on_startup);
        assert!(parsed.skipped_update_version.is_none());
        assert_eq!(parsed.theme, AppTheme::StudioMidnight);
        assert!(parsed.show_tooltips);
        assert_eq!(parsed.list_text_size, 13.0);
        assert!(!parsed.center_nav_tabs);
        assert!(parsed.sonic_map_needle_drop);
        assert_eq!(parsed.needle_drop_percent, 25);
        assert!(!parsed.continuous_autoplay);
        assert!(parsed.regene_auto_advance_play);
    }

    #[test]
    fn ui_and_needle_drop_config_defaults_and_legacy_toml_deserialize() {
        let def = AppConfig::default();
        assert!(def.show_tooltips);
        assert_eq!(def.list_text_size, 13.0);
        assert!(!def.center_nav_tabs);
        assert!(def.sonic_map_needle_drop);
        assert_eq!(def.needle_drop_percent, 25);
        assert!(!def.continuous_autoplay);
        assert!(def.regene_auto_advance_play);
        assert!(def.auto_play_next_on_delete);
        assert_eq!(def.button_accent_preset, ButtonAccentPreset::ThemeDefault);
        assert_eq!(def.custom_button_accent_rgb, [148, 163, 184]);
        assert!(def.regene_quick_genre_pills.is_empty());
        assert!(!def.regene_show_all_library_tracks);
        assert!(!def.set_builder_show_playlists);
        assert!(def.last_approved_regene_genre.is_none());

        let custom_toml = r#"
            show_tooltips = false
            list_text_size = 16.5
            center_nav_tabs = true
            sonic_map_needle_drop = false
            needle_drop_percent = 40
            continuous_autoplay = true
            regene_auto_advance_play = false
            auto_play_next_on_delete = false
            button_accent_preset = "AmberGold"
            custom_button_accent_rgb = [210, 140, 60]
            regene_quick_genre_pills = ["Tech House", "Minimal"]
            regene_show_all_library_tracks = true
            set_builder_show_playlists = true
            last_approved_regene_genre = "Deep Tech"
        "#;
        let parsed: AppConfig = toml::from_str(custom_toml).unwrap();
        assert!(!parsed.show_tooltips);
        assert_eq!(parsed.list_text_size, 16.5);
        assert!(parsed.center_nav_tabs);
        assert!(!parsed.sonic_map_needle_drop);
        assert_eq!(parsed.needle_drop_percent, 40);
        assert!(parsed.continuous_autoplay);
        assert!(!parsed.regene_auto_advance_play);
        assert!(!parsed.auto_play_next_on_delete);
        assert_eq!(parsed.button_accent_preset, ButtonAccentPreset::AmberGold);
        assert_eq!(parsed.custom_button_accent_rgb, [210, 140, 60]);
        assert_eq!(
            parsed.regene_quick_genre_pills,
            vec!["Tech House".to_string(), "Minimal".to_string()]
        );
        assert!(parsed.regene_show_all_library_tracks);
        assert!(parsed.set_builder_show_playlists);
        assert_eq!(
            parsed.last_approved_regene_genre.as_deref(),
            Some("Deep Tech")
        );

        let serialized = toml::to_string(&parsed).unwrap();
        let round_tripped: AppConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(round_tripped.button_accent_preset, ButtonAccentPreset::AmberGold);
        assert_eq!(round_tripped.custom_button_accent_rgb, [210, 140, 60]);
        assert_eq!(
            round_tripped.regene_quick_genre_pills,
            vec!["Tech House".to_string(), "Minimal".to_string()]
        );
        assert!(round_tripped.regene_show_all_library_tracks);
        assert!(round_tripped.set_builder_show_playlists);
        assert_eq!(
            round_tripped.last_approved_regene_genre.as_deref(),
            Some("Deep Tech")
        );
    }

    #[test]
    fn genre_family_crud_overrides_and_normalization_work() {
        assert_eq!(normalize_genre_key("Minimal / Deep Tech"), "minimal deep tech");
        assert_eq!(normalize_genre_key("Minimal Deep Tech"), "minimal deep tech");
        assert_eq!(normalize_genre_key("Drum & Bass"), "drum bass");

        let mut cfg = AppConfig::default();
        assert!(cfg.genre_families.iter().any(|f| f.name == "Dub"));
        assert!(cfg.genre_families.iter().any(|f| f.name == "Techno"));

        // Add, override, rename, reorder, delete, reset
        assert!(cfg.add_genre_family("Afro & Latin", vec!["afro".into(), "latin".into()]));
        assert!(!cfg.add_genre_family("Afro & Latin", vec![]));
        assert!(!cfg.add_genre_family("Other", vec![]));

        cfg.set_genre_family_override("Latin Tech", "Afro & Latin");
        assert!(cfg.has_genre_family_override("latin / tech"));
        assert!(cfg.rename_genre_family("Afro & Latin", "Latin Grooves"));
        assert_eq!(
            cfg.genre_family_overrides.get("latin tech").map(String::as_str),
            Some("Latin Grooves")
        );

        let last_idx = cfg.genre_families.len() - 1;
        assert!(cfg.move_genre_family("Latin Grooves", -1));
        assert_eq!(cfg.genre_families[last_idx - 1].name, "Latin Grooves");
        assert!(!cfg.move_genre_family("Latin Grooves", 99));

        assert!(cfg.delete_genre_family("Latin Grooves"));
        assert!(!cfg.has_genre_family_override("Latin Tech"));

        cfg.reset_genre_families_to_defaults();
        assert!(!cfg.genre_families.is_empty());
        assert!(cfg.genre_family_overrides.is_empty());
    }

    #[test]
    fn extra_metadata_columns_for_regene_and_ai_toggle_and_roundtrip() {
        let mut cfg = AppConfig::default();
        assert!(cfg.visible_regene_extra_columns().is_empty());
        assert!(cfg.visible_ai_extra_columns().is_empty());

        cfg.set_regene_extra_column_visible(LibraryColumn::Size, true);
        cfg.set_regene_extra_column_visible(LibraryColumn::Bpm, true);
        // Ignores Genre/Actions in extra metadata list
        cfg.set_regene_extra_column_visible(LibraryColumn::Genre, true);
        assert_eq!(
            cfg.visible_regene_extra_columns(),
            vec![LibraryColumn::Bpm, LibraryColumn::Size]
        );
        cfg.set_regene_extra_column_visible(LibraryColumn::Bpm, false);
        assert_eq!(cfg.visible_regene_extra_columns(), vec![LibraryColumn::Size]);

        cfg.show_all_ai_extra_columns();
        assert_eq!(cfg.visible_ai_extra_columns(), EXTRA_METADATA_COLUMNS);
        cfg.reset_ai_extra_columns();
        assert!(cfg.visible_ai_extra_columns().is_empty());
    }
}
