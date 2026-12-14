use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use egui::{Color32, RichText, ScrollArea};
use muz_core::AppConfig;

use crate::app::ActiveTab;
use crate::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_orange, accent_pink, accent_purple,
    best_text_on_fill, bg_elevated, bg_surface, border_subtle, card_frame, status_pill,
    text_muted, text_primary,
};

pub const ONLINE_MANUAL_URL: &str = "https://mlabsnz2022.github.io/muzjetter/manual.html";
pub const ONLINE_PDF_URL: &str =
    "https://mlabsnz2022.github.io/muzjetter/MuzJetter-User-Manual.pdf";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TourAnchor {
    ModeSwitcher,
    ScanAction,
    FolderPickers,
    AutoWatch,
    NavTabs,
    DashboardContent,
    LibraryControls,
    ZipCleanupArea,
    ReGenreControls,
    AiDetectorControls,
    HelpButton,
}

#[derive(Default)]
pub struct TourAnchors {
    rects: HashMap<TourAnchor, egui::Rect>,
}

impl TourAnchors {
    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn record(&mut self, anchor: TourAnchor, rect: egui::Rect) {
        self.rects.insert(anchor, rect);
    }

    pub fn get(&self, anchor: TourAnchor) -> Option<egui::Rect> {
        self.rects.get(&anchor).copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TourTrack {
    DownloadsOrganizer,
    DjTagOnly,
}

impl TourTrack {
    pub fn label(self) -> &'static str {
        match self {
            Self::DownloadsOrganizer => "Downloads Organizer Tour",
            Self::DjTagOnly => "DJ Tag-Only Tour",
        }
    }

    pub fn steps(self) -> &'static [TourStep] {
        match self {
            Self::DownloadsOrganizer => DOWNLOADS_TOUR_STEPS,
            Self::DjTagOnly => DJ_TAG_ONLY_TOUR_STEPS,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ActiveTour {
    pub track: TourTrack,
    pub step: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct TourStep {
    pub anchor: TourAnchor,
    pub target_tab: Option<ActiveTab>,
    pub title: &'static str,
    pub body: &'static str,
    pub tip: Option<&'static str>,
}

pub const DOWNLOADS_TOUR_STEPS: &[TourStep] = &[
    TourStep {
        anchor: TourAnchor::ModeSwitcher,
        target_tab: None,
        title: "1. Choose Your Mode Anytime",
        body: "Switch between Sort Downloads (full MP3/WAV/FLAC/AIFF/M4A organizer), Packs & Apps (sample pack & plugin ZIPs only), and DJ Tag-Only (edit Rekordbox/Serato tags in place without moving files).",
        tip: Some("Tip: Mode profiles keep separate SQLite databases so DJ libraries and inbox downloads stay isolated."),
    },
    TourStep {
        anchor: TourAnchor::FolderPickers,
        target_tab: Some(ActiveTab::Dashboard),
        title: "2. Pick Watch & Output Folders",
        body: "Set Watch Folder to your incoming downloads inbox, and Output Folder to your organized library destination. MuzJetter runs a 4-layer safety check to warn you before moving files out of an existing Rekordbox/Serato/Traktor folder.",
        tip: Some("Tip: Enable Copy Mode or Dry Run if you want to preview without touching source files."),
    },
    TourStep {
        anchor: TourAnchor::ScanAction,
        target_tab: Some(ActiveTab::Dashboard),
        title: "3. Scan Now or Auto-Watch",
        body: "Click Scan Now to process ready downloads immediately (partial .crdownload/.part or locked files wait safely). Turn on Auto-Watch so newly finished downloads organize automatically in the background.",
        tip: Some("Tip: Repeated scans skip already-processed files per source folder unless new files arrive."),
    },
    TourStep {
        anchor: TourAnchor::DashboardContent,
        target_tab: Some(ActiveTab::Dashboard),
        title: "4. Clean MUSIC\\ Genres & Utility Buckets",
        body: "Music genres live neatly inside <Output>\\MUSIC\\<Genre>\\ while SETS, DUPES, UNKNOWN, ERRORED, LOOPS, AI_GENERATED, SAMPLEPACKS, and APPS stay separated at the root. Have older root genre folders? Click Tidy into MUSIC\\.",
        tip: Some("Tip: Toggle Families to group subgenres virtually in the UI without nesting disk folders."),
    },
    TourStep {
        anchor: TourAnchor::ZipCleanupArea,
        target_tab: Some(ActiveTab::ZipCleanup),
        title: "5. Smart ZIP Verification & ERRORED Salvage",
        body: "Music ZIPs are CRC32-verified before queuing here for safe Recycle Bin deletion. Sample packs and VST/app installers route to SAMPLEPACKS\\ or APPS\\. Broken ZIPs salvage any readable tracks first and quarantine the archive to ERRORED\\ without blocking other files.",
        tip: Some("Tip: Nothing is deleted from disk until you review and confirm in ZIP Cleanup."),
    },
    TourStep {
        anchor: TourAnchor::LibraryControls,
        target_tab: Some(ActiveTab::Library),
        title: "6. Crate Prep, Edit Tags (E) & Set Builder",
        body: "Click any track to play or scrub with Shift+0-9 needle-drop. Filter by colored genre pills, right-click headers for Key/BPM/Comment/Folder columns, press G to move & retag genres, press E for multi-field Tag Editor, or build sets in Set Builder.",
        tip: Some("Tip: Set Builder exports numbered tracks plus an .m3u8 playlist right into SETS\\."),
    },
    TourStep {
        anchor: TourAnchor::ReGenreControls,
        target_tab: Some(ActiveTab::ReGenre),
        title: "7. Offline ONNX AI Tools & Instant Help (F1)",
        body: "Re-genre Lab checks audio against 400 Discogs styles locally with zero cloud uploads, and AI Detector spots Suno/Udio neural-vocoder fakeprints. Press F1 or click Help anytime for context guides and the full PDF manual.",
        tip: Some("Tip: You can replay either tour or open the PDF Manual from Help -> Quick Actions."),
    },
];

pub const DJ_TAG_ONLY_TOUR_STEPS: &[TourStep] = &[
    TourStep {
        anchor: TourAnchor::ModeSwitcher,
        target_tab: None,
        title: "1. Welcome to DJ Tag-Only Mode (Zero Moves)",
        body: "DJ Tag-Only Mode is built for existing Rekordbox, Serato, Traktor, Engine DJ, and VirtualDJ libraries. Your audio files stay locked in their exact folders so cue points, beatgrids, and playlists never break.",
        tip: Some("Look for the green Files Never Moved shield badge: move/extract actions are blocked at the engine level."),
    },
    TourStep {
        anchor: TourAnchor::FolderPickers,
        target_tab: Some(ActiveTab::Dashboard),
        title: "2. Select Your DJ Music Folder & Scan Library",
        body: "Pick your existing DJ collection folder above, then click Scan Library. MuzJetter indexes MP3, WAV, FLAC, AIFF, and M4A tracks read-only by their true embedded audio tags while skipping _Serato_, PIONEER, and Engine Library system folders.",
        tip: Some("Tracks missing a Genre tag appear under Untagged so you can clean them up fast."),
    },
    TourStep {
        anchor: TourAnchor::LibraryControls,
        target_tab: Some(ActiveTab::Library),
        title: "3. Fast Keyboard Auditioning in LIBRARY",
        body: "Navigate tracks with Up/Down or W/S, hit Space to Play/Pause, Enter to advance to the next track, and Shift+0-9 for instant 0%-90% needle-drop previewing (keys 1-6 switch main tabs). Right-click any column header to show Key, BPM, Comment, and Folder columns.",
        tip: Some("Enable Auto-play or Needle-drop 25% right above the track table for rapid crate digging."),
    },
    TourStep {
        anchor: TourAnchor::NavTabs,
        target_tab: Some(ActiveTab::Library),
        title: "4. Tag Genre (G) & Edit Tags (E) Safely In-Place",
        body: "Press G to update Genre on one or many tracks, or press E to edit Genre, Artist, Title, Album, BPM, Key, and Comment in place. Artwork, ID3v2 cues (Serato GEOB / Traktor PRIV), and WAV dual RIFF+ID3v2 tags are preserved.",
        tip: Some("Bulk Edit lets you tick only Genre, Album, or Comment across dozens of tracks at once."),
    },
    TourStep {
        anchor: TourAnchor::ReGenreControls,
        target_tab: Some(ActiveTab::ReGenre),
        title: "5. Offline AI Genre Fix & AI Track Flagging",
        body: "Run Re-genre Lab (400 Discogs styles, 100% offline) to find wrong or Untagged tracks and write approved genres directly into the files in place. In AI Detector, click Tag Comment [AI?] to mark suspicious tracks in Comment without moving them.",
        tip: Some("Inside LIBRARY or Rekordbox/Serato, simply filter Comment for [AI?] to isolate flagged tracks."),
    },
    TourStep {
        anchor: TourAnchor::HelpButton,
        target_tab: Some(ActiveTab::Library),
        title: "6. Reload Tags in Rekordbox / Serato & Help (F1)",
        body: "After editing tags, refresh your DJ software's cache: in Rekordbox select tracks -> Right-click -> Reload Tags; in Serato click Files -> Rescan ID3 Tags; in Traktor right-click -> Check Consistency. Press F1 anytime for guides or the PDF manual.",
        tip: Some("You are ready to dig! Open Context Help (F1) anytime to search topics or replay this tour."),
    },
];

#[derive(Default)]
pub struct HelpViewState {
    pub open: bool,
    pub search: String,
    pub active_tour: Option<ActiveTour>,
}

pub enum HelpAction {
    None,
    StartTour(TourTrack),
    CloseDrawer,
    MarkTourFinished,
}

#[derive(Debug, Clone, Copy)]
pub struct HelpTopic {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub keywords: &'static str,
    pub body: &'static str,
}

pub const HELP_TOPICS: &[HelpTopic] = &[
    HelpTopic {
        id: "dj_tag_only",
        category: "DJ Libraries",
        title: "DJ Tag-Only Mode (Never Moves Files)",
        keywords: "dj tag-only rekordbox serato traktor engine virtualdj in-place lock",
        body: "Designed for DJs with existing collections. Pick your library folder and click Scan Library. MuzJetter reads embedded tags (never overwriting genres from parent folder names), marks missing tags as Untagged, and blocks all file moves at the engine level. Editing Genre (G), Edit Tags (E), Re-genre Lab, and AI Comment [AI?] write directly into audio files while keeping file paths, artwork, Serato GEOB cues, and Traktor PRIV frames intact.",
    },
    HelpTopic {
        id: "dj_reload_tags",
        category: "DJ Libraries",
        title: "Refreshing Updated Tags Inside Rekordbox, Serato & Traktor",
        keywords: "reload tags rescan id3 rekordbox serato traktor engine virtualdj refresh",
        body: "DJ apps cache track metadata inside their own database. After MuzJetter writes tags in place:\n- Rekordbox: Select tracks -> Right-click -> Reload Tags.\n- Serato DJ: Open Files panel -> click Rescan ID3 Tags (or Rescan All).\n- Traktor: Select tracks -> Right-click -> Read ID3 Tag (or Check Consistency).\n- VirtualDJ: Right-click -> File Info -> Reload Tags.\n- Engine DJ: Right-click -> Re-import Track Info.",
    },
    HelpTopic {
        id: "formats",
        category: "Formats & Tags",
        title: "Supported Audio Formats (MP3, WAV, FLAC, AIFF, M4A)",
        keywords: "mp3 wav flac aiff aif m4a aac alac lossless riff id3v2 vorbis mp4",
        body: "MuzJetter scans, plays, analyzes (ONNX Re-genre & AI Detector), and writes tags for MP3, WAV, FLAC, AIFF (.aiff/.aif), and M4A. On WAV files, MuzJetter automatically writes both ID3v2 (used by Rekordbox/Serato/Traktor) and RIFF INFO (used by Windows Explorer) so both stay synchronized.",
    },
    HelpTopic {
        id: "edit_tags",
        category: "Tag Editing",
        title: "Multi-Field Tag Editor (E) & Quick Genre Tagging (G)",
        keywords: "edit tags genre artist title album bpm key comment bulk ctrl e g",
        body: "Select one or multiple tracks and press E (or click Edit Tags) to edit Genre, Artist, Title, Album, BPM, Key, and Comment in place. In bulk mode, tick only the fields you want to overwrite or clear; unticked fields stay untouched per file. Press G for instant genre-only reassignment with live autocomplete.",
    },
    HelpTopic {
        id: "music_layout",
        category: "Downloads Organizer",
        title: "Output Folder Layout: <Output>\\MUSIC\\<Genre>\\ & Utility Buckets",
        keywords: "music folder utility buckets tidy sets dupes unknown errored loops samplepacks apps ai_generated",
        body: "In Downloads Organizer mode, sorted music genres live inside <Output>\\MUSIC\\<Genre>\\ so utility folders stay clean at the root: SETS, DUPES, UNKNOWN, ERRORED, LOOPS, AI_GENERATED, SAMPLEPACKS, and APPS. If you upgraded from an older version with root genre folders, click Tidy into MUSIC\\ on Dashboard or in Settings to move them cleanly and update SQLite paths.",
    },
    HelpTopic {
        id: "broken_zips",
        category: "ZIP Processing",
        title: "Broken ZIP Salvage & ERRORED\\ Quarantine",
        keywords: "zip corrupt broken incomplete truncated errored beatport question mark sanitize",
        body: "If a ZIP archive is damaged or incomplete, MuzJetter never stalls other downloads. Any readable audio entries are extracted, verified, and sorted normally while the broken or unreadable archive moves to <Output>\\ERRORED\\ for review. Track filenames containing characters like '?' (common in Beatport ZIPs) are automatically sanitized for Windows.",
    },
    HelpTopic {
        id: "smart_zip_cleanup",
        category: "ZIP Processing",
        title: "Smart ZIP Classification & Safe ZIP Cleanup",
        keywords: "zip samplepack app vst crc32 ambiguous review recycle bin",
        body: "Incoming ZIPs are classified automatically as Full Music Tracks (extracted & sorted by genre), Sample Packs (routed to SAMPLEPACKS\\ preserving internal pack hierarchy), or Apps/Plugins (routed to APPS\\). Ambiguous archives pause in ZIP Cleanup for your choice. Processed ZIPs wait in ZIP Cleanup for Recycle Bin or permanent deletion.",
    },
    HelpTopic {
        id: "dedupe",
        category: "Downloads Organizer",
        title: "Duplicate Protection (Size + BLAKE3 vs Strict Size-Only)",
        keywords: "dupe duplicate blake3 hash strict size filter",
        body: "Incoming tracks are checked against your active database using exact file size followed by a BLAKE3 cryptographic hash (or Strict Size-Only if chosen in Settings). Duplicates route to <Output>\\DUPES\\ and appear under the DUPES filter tab in LIBRARY.",
    },
    HelpTopic {
        id: "library_browser",
        category: "LIBRARY",
        title: "LIBRARY Filtering, Colored Genre Pills & Custom Columns",
        keywords: "library search pills solo exclude pin sort columns bpm key comment folder duration",
        body: "Use subtabs (All / Sorted or Tagged / UNKNOWN or Untagged / DUPES), live search (Ctrl+F or /), and colored genre pills. Left-click pills to multi-filter, right-click pills to Solo or Pin First, or toggle Exclude to invert. Right-click any table header to sort ascending/descending or show/hide BPM, Key, Duration, Format, Album, Comment, Folder, Source, Size, and Date Added.",
    },
    HelpTopic {
        id: "audio_player",
        category: "Audio Audition",
        title: "Inline Player, Glitch-Free Scrubbing, Device Recovery & Auto-Play Next",
        keywords: "play pause scrub seek needle drop mute output device rodio declick disconnect usb dac recover delete continuous autoplay",
        body: "Click any track title to play/stop immediately, or navigate with Up/Down or W/S and press Space. Shift+0-9 jumps to 0%-90% of the track, Left/A and Right/D seek +/-10s (+/-30s with Shift), Ctrl+Mouse Wheel over any playbar scrubs quickly (+Shift for fine steps), and the header Master Volume knob supports drag or Ctrl+Wheel (M / right-click mutes). DeclickSource micro-fades remove seek clicks, and if an outboard DAC or audio driver disconnects mid-track, a virtual clock keeps tracking playback seamlessly and restores audio automatically once the device returns.",
    },
    HelpTopic {
        id: "set_builder",
        category: "LIBRARY",
        title: "DJ Set / Playlist Builder, Focus Controls & SETS\\ Export",
        keywords: "set playlist builder m3u8 export order copy move numbered sets ai detector drag reorder focus tab f6 camelot smart flow color multi select batch ctrl alt",
        body: "Press P (or Ctrl+1..0 to route directly to playlists 1-10, Alt+1..0 to select target playlist 1-10) or drag tracks from LIBRARY, Sonic Map, Re-genre Lab, or AI Detector straight into Set Builder playlists stored in SQLite. Use Mouse Back/Forward buttons to toggle between Tracks and Playlists views. In Playlists view, single-click a playlist box to set it as the P target, click its name or double-click the box to open it, drag anywhere on a box to reorder, right-click for custom swatch/RGB colors, or toggle Select Sets next to Export Set Folder to check multiple playlists for batch export.",
    },
    HelpTopic {
        id: "sonic_map",
        category: "Sonic Discovery",
        title: "Sonic Map (Interactive Galaxy, Axes & Playlist Journey Overlay)",
        keywords: "sonic map planet galaxy axes energy dna sub-bass bpm lock camelot harmonic key lasso hover audition playlist overlay journey",
        body: "Open the yellow Planet tab (key 3) and click Build Sonic Map to compute offline Elemental Audio DNA + optional Discogs-EffNet subcultures. Switch between Sonic Galaxy and Sound Axes, color by Sonic Energy, Genre, BPM Heatmap, or Key Match, toggle Hover Audition, inspect Top 10 Sonic Neighbors, Shift+Drag to lasso pockets into Set Builder, enable Active Playlist Overlay to trace your open Set Builder playlist as #1..#N directional journey lines, or right-click any dot for DJ actions.",
    },
    HelpTopic {
        id: "regene_lab",
        category: "Local AI Tools",
        title: "Re-genre Lab: Parallel ONNX, Quick-Assign, Columns & All Library Tracks",
        keywords: "regene re-genre onnx audio genre analyzer quick assign pills all library tracks genre filter last approved progress bar cancel columns sort parallel",
        body: "Re-genre Lab (purple cycling arrows tab, key 5) analyzes audio locally using multi-threaded Discogs-EffNet400 inference (~18 MB download) and can run simultaneously with AI Detector (each task has its own Cancel button in Tasks). Toggle All Library Tracks to browse & filter your whole collection, sort or show/hide all 13 Library metadata columns (BPM, Key, Duration, Format, Album, etc.) via Sort/Columns menus or header right-click, use Quick-Assign pills or Y/K/O/G shortcuts, and track Apply progress live.",
    },
    HelpTopic {
        id: "ai_detector",
        category: "Local AI Tools",
        title: "AI-Generated Music Detector, Metadata Columns & Set Builder",
        keywords: "ai detector suno udio fakeprint ismir likely ai comment tag ignore set builder delete columns sort parallel",
        body: "Open the pink Robot Head tab (key 6) to scan tracks >= 10s locally using multi-core spectral fakeprint ONNX inference (~15 KB download) + tag hints (can run simultaneously with Re-genre Lab). Clean 0% tracks stay hidden, Ignore clears false positives, Sort/Columns menus unlock all 13 Library metadata categories, and Set Builder lets you curate tracks directly or move/Recycle flagged files with Auto-play Next on Delete.",
    },
    HelpTopic {
        id: "undo_redo",
        category: "Safety & Automation",
        title: "50-Step Undo, Redo & Action History (Ctrl+Z / Ctrl+Y)",
        keywords: "undo redo history ctrl z y shift bin recycle delete tag merge quick assign regene",
        body: "Use Ctrl+Z (Undo), Ctrl+Y / Ctrl+Shift+Z (Redo), the inline Undo button in Set Builder, or the top-bar Undo/Redo/History buttons to step through up to 50 recent actions: playlist edits (Clear, track Remove/Move/Sort/Reorder, Deleted Playlists, Rename & Colors), genre reclassifications, duplicate folder merges, Quick-Assign moves, Edit Tags changes, Re-genre passes, AI ignores/moves, and Recycle Bin deletions (with automatic NTFS $Recycle.Bin fallback).",
    },
    HelpTopic {
        id: "genre_families_merge",
        category: "Library Organization",
        title: "Editable Genre Families & Duplicate / Similar Genre Folder Merge",
        keywords: "genre families similar merge punctuation twins folders progress bar cleanup",
        body: "Group related subgenres virtually on Dashboard using Families -> Edit Families (or in Settings -> Genres & Families) without nesting folders on disk. Click the Similar alert badge to spot near-duplicate genre names (case, spaces, slashes, hyphens) and merge them in 1 click with live progress and optional embedded tag synchronization, plus automatic punctuation-twin merging on new imports.",
    },
    HelpTopic {
        id: "themes_appearance",
        category: "Settings",
        title: "8 Color Themes, Vector UI Icons, Playhead & Settings Sidebar",
        keywords: "theme dark light accent button border color icon nav badge settings sidebar text size tooltips playhead scrubber",
        body: "Switch across 8 WCAG-checked dark & light themes in Settings (with a left category sidebar & search bar), customize button/border accent color, resize global list text, or toggle tooltips. Vector icons render crisply across all buttons and tabs (1-6) alongside a high-contrast transport/row playhead scrubber and neutral context menus. Click Settings again to return to your previous tab.",
    },
    HelpTopic {
        id: "watch_safety",
        category: "Safety & Automation",
        title: "Auto-Watch, Copy Mode, Dry Run & Clear Activity Log",
        keywords: "auto watch catch-up sweep settle delay copy dry run undo clear log",
        body: "Auto-Watch reacts instantly to new downloads after a configurable settle delay while skipping .crdownload/.part/locked files. Copy Mode keeps Watch Folder originals intact; Dry Run simulates passes with zero writes. You can undo the last Organizer loose-file move batch or click Clear Log on Dashboard to tidy the activity feed.",
    },
    HelpTopic {
        id: "multi_library",
        category: "Settings",
        title: "Multi-Library Profiles (Organizer & DJ Tag-Only)",
        keywords: "profiles switch library database sqlite active library settings",
        body: "Each folder/mode can have its own remembered profile and isolated SQLite database under %APPDATA%\\MuzJetter\\config\\libraries\\. Switch between your Downloads Organizer library and one or more DJ Tag-Only folders anytime via the top mode switcher or Active Library dropdown.",
    },
    HelpTopic {
        id: "shortcuts",
        category: "Reference",
        title: "Complete Keyboard Shortcuts Cheat Sheet",
        keywords: "shortcuts keys hotkeys f1 g e p space enter w a s d 0 9 1 6 shift ctrl z y undo redo tab f6 alt mouse wheel",
        body: "F1: Context Help | 1..6: Switch tabs | Tab / F6: Switch keyboard focus between Main View & Set Builder | Alt+Up/Down: Move track in Set Builder | Alt+1..0: Select playlist #1..10 for P | Ctrl+1..0: Send playing/selected track(s) to playlist #1..10 | Ctrl+Wheel (hover playbar / volume knob): Scrub track / adjust Master Volume (+Shift fine) | Mouse Back/Forward: Toggle Tracks <-> Playlists | Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z: Undo / Redo | Up/Down or W/S: Navigate active panel (+Shift select) | Space: Play/Pause | Enter: Play next (or open playlist) | Left/A & Right/D: Seek -10s/+10s (+Shift 30s) | Shift+0..9: Needle-drop | M: Mute | G: Assign Genre | E: Edit Tags | P: Add to Set | Ctrl+F or /: Search | Del: Recycle Bin / Remove from Set.",
    },
];

pub fn help_topics_matching(query: &str) -> Vec<&'static HelpTopic> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return HELP_TOPICS.iter().collect();
    }
    let terms: Vec<&str> = q.split_whitespace().collect();
    HELP_TOPICS
        .iter()
        .filter(|t| {
            let title = t.title.to_ascii_lowercase();
            let cat = t.category.to_ascii_lowercase();
            let kw = t.keywords.to_ascii_lowercase();
            let body = t.body.to_ascii_lowercase();
            terms.iter().all(|term| {
                title.contains(term) || cat.contains(term) || kw.contains(term) || body.contains(term)
            })
        })
        .collect()
}

pub fn open_pdf_manual() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let local = dir.join("MuzJetter-User-Manual.pdf");
            if local.is_file() {
                open_uri_or_path(&local.to_string_lossy());
                return;
            }
        }
    }
    let repo_doc = Path::new("docs").join("MuzJetter-User-Manual.pdf");
    if repo_doc.is_file() {
        open_uri_or_path(&repo_doc.to_string_lossy());
        return;
    }
    open_uri_or_path(ONLINE_PDF_URL);
}

pub fn open_online_manual() {
    open_uri_or_path(ONLINE_MANUAL_URL);
}

pub fn open_uri_or_path(target: &str) {
    #[cfg(windows)]
    {
        let _ = Command::new("explorer").arg(target).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = target;
    }
}

fn screen_guide(active_tab: ActiveTab, in_place: bool) -> (&'static str, &'static [&'static str]) {
    match (active_tab, in_place) {
        (ActiveTab::Dashboard, true) => (
            "Dashboard (DJ Tag-Only Mode)",
            &[
                "KPI cards track Tagged tracks, distinct Genres, Untagged files missing ID3 genres, and pending Re-genre proposals.",
                "Select your Rekordbox / Serato / Traktor library folder above and click Scan Library to index MP3, WAV, FLAC, AIFF, and M4A tracks read-only.",
                "Click any genre pill or name on the left to jump straight to those tracks in LIBRARY, or use Families to group subgenres virtually.",
            ],
        ),
        (ActiveTab::Dashboard, false) => (
            "Dashboard (Downloads Organizer)",
            &[
                "Top Output Buckets bar gives 1-click Explorer access to MUSIC\\ and separated buckets (SETS, DUPES, UNKNOWN, ERRORED, LOOPS, AI_GENERATED, SAMPLEPACKS, APPS).",
                "Genre Folders (MUSIC) lists sorted genres inside <Output>\\MUSIC\\. If legacy root folders exist, click Tidy into MUSIC\\ to migrate them cleanly.",
                "Use Scan Now for on-demand passes, Auto-Watch for instant background sorting, or Clear Log to reset the activity feed.",
            ],
        ),
        (ActiveTab::Library, true) => (
            "LIBRARY (DJ Tag-Only Crate & Tagging)",
            &[
                "Files here are NEVER moved. Filter All / Tagged / Untagged, search by filename, artist, title, Key, Comment, or folder path (Ctrl+F or /).",
                "Audition fast: Space (play/pause), W/S or Up/Down (step), Shift+0-9 (0%-90% needle-drop), Left/Right (+/-10s), 1-6 (switch tabs).",
                "Press G for fast Genre tag writing, or E (Edit Tags) for single/bulk editing of Genre, Artist, Title, Album, BPM, Key & Comment.",
                "Right-click column headers to show Key, Comment, and Folder columns. Reload Tags in Rekordbox or Rescan ID3 in Serato after saving.",
            ],
        ),
        (ActiveTab::Library, false) => (
            "LIBRARY (Crate Prep, Tagging & Set Builder)",
            &[
                "Filter All / Sorted / UNKNOWN / DUPES and combine colored genre pills (left-click to filter, right-click to Solo/Pin, toggle Exclude).",
                "Audition tracks inline with Space, W/S, and Shift+0-9 needle-drop (keys 1-6 switch tabs). Press G to move & retag Genre, or E to edit all 7 ID3/audio tags in place.",
                "Press P or open Set Builder on the right to build ordered DJ sets and export numbered files + .m3u8 playlists into SETS\\.",
            ],
        ),
        (ActiveTab::SonicMap, _) => (
            "Sound Map (Interactive Sonic Galaxy & Axes)",
            &[
                "Maps tracks by how they actually sound (Sub-Bass, Kick Punch, Air/Shimmer, Energy, Organic vs Electronic, Major/Minor) plus optional Discogs-EffNet subcultures.",
                "Scroll to zoom, drag to pan, double-click to reset, enable Hover Audition to needle-drop as you glide, or click any dot to inspect Elemental DNA & Top 10 Sonic Neighbors.",
                "Shift+Drag to lasso any pocket of tracks and send them straight into Set Builder, or narrow dots live with BPM Lock, Harmonic Key Match, Genre, and F3 search.",
            ],
        ),
        (ActiveTab::ZipCleanup, _) => (
            "ZIP Cleanup & Archive Review",
            &[
                "Ambiguous ZIPs (mixed loops vs full tracks) wait at the top until you choose Music Tracks, Sample Pack, or App Package.",
                "Verified processed ZIPs appear below with entry counts and sizes so you can safely send originals to Recycle Bin or Keep them.",
                "Corrupt or incomplete ZIPs salvage all readable tracks first, then move automatically to <Output>\\ERRORED\\.",
            ],
        ),
        (ActiveTab::ReGenre, true) => (
            "Re-genre Lab (In-Place AI Genre Analysis)",
            &[
                "Analyze Untagged or any genre locally with Discogs-EffNet400, or toggle All Library Tracks + Genre dropdown to browse every track.",
                "Use Quick-Assign genre pills, Y/K/O/G shortcuts, or right-click Use Last Approved to stage or assign genres with auto-advance.",
                "Click Write Approved Tags In-Place (with live progress bar & Cancel) to update tags cleanly without moving files.",
            ],
        ),
        (ActiveTab::ReGenre, false) => (
            "Re-genre Lab (AI Genre Analysis & Relocation)",
            &[
                "Analyze UNKNOWN, Sorted, or All tracks locally, or toggle All Library Tracks + Genre dropdown to inspect & re-genre any library track.",
                "Pin Quick-Assign genre pills for 1-click retag & move, use Y/K/O/G or right-click Use Last Approved, and undo anytime via Ctrl+Z.",
                "Click Apply Approved Changes (live progress bar & Cancel) to write tags and relocate tracks to <Output>\\MUSIC\\<NewGenre>\\.",
            ],
        ),
        (ActiveTab::AiDetector, true) => (
            "AI Detector (Comment [AI?] Tagging & Set Builder)",
            &[
                "Downloads the ~15 KB ISMIR 2025 spectral fakeprint model locally to spot Suno / Udio artifacts while hiding 0% clean tracks.",
                "Audition flagged rows, click Ignore on false positives, or build/export sets directly from the right-hand Set Builder panel.",
                "Click Tag Comment [AI?] in place or Delete to Recycle Bin (automatically advances playback to the next track).",
            ],
        ),
        (ActiveTab::AiDetector, false) => (
            "AI Detector (Fakeprint Scanner & Set Builder)",
            &[
                "Runs local spectral deconvolution + tag hints on tracks >= 10s, hiding 0% tracks and displaying AI% badges inside LIBRARY.",
                "Queue tracks into Set Builder right on this tab, Ignore false positives, move flagged tracks to AI_GENERATED\\, or Recycle Bin (auto-plays next).",
            ],
        ),
        (ActiveTab::Settings, _) => (
            "Settings, Appearance, Profiles & Genre Families",
            &[
                "Browse organized sections (General, Audio & Playback, Dedupe & ZIP, Genres & Families, Appearance, Libraries & Data, Updates) or search anytime.",
                "Pick from 8 dark/light themes, customize default button/border accent color, adjust list text size, configure Needle-drop %, and pick your audio device.",
                "Manage Remembered Output Libraries, customize Genre Aliases & Families, or click the Settings gear icon again to return to your previous tab.",
            ],
        ),
    }
}

pub fn render_help_drawer(
    ctx: &egui::Context,
    active_tab: ActiveTab,
    config: &AppConfig,
    state: &mut HelpViewState,
) -> HelpAction {
    if !state.open {
        return HelpAction::None;
    }

    let mut action = HelpAction::None;
    let in_place = config.is_in_place_mode();

    let screen_w = ctx.screen_rect().width();
    let max_w = (screen_w - 560.0).clamp(240.0, 460.0);
    let min_w = 240.0_f32.min(max_w);
    let default_w = 340.0_f32.min(max_w);

    egui::SidePanel::right("context_help_panel")
        .resizable(true)
        .default_width(default_w)
        .min_width(min_w)
        .max_width(max_w)
        .show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("❓ Context Help (F1)")
                        .size(16.0)
                        .strong()
                        .color(accent_cyan()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("✕ Close").clicked() {
                        action = HelpAction::CloseDrawer;
                    }
                });
            });
            ui.separator();

            // 1. Live Screen Guide
            let (guide_title, guide_bullets) = screen_guide(active_tab, in_place);
            card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    status_pill(
                        ui,
                        if in_place {
                            "DJ Tag-Only Mode"
                        } else {
                            "Organizer Mode"
                        },
                        if in_place {
                            accent_emerald()
                        } else {
                            accent_cyan()
                        },
                    );
                });
                ui.add_space(3.0);
                ui.label(
                    RichText::new(guide_title)
                        .size(13.5)
                        .strong()
                        .color(text_primary()),
                );
                ui.add_space(4.0);
                for bullet in guide_bullets {
                    ui.label(RichText::new(format!("• {bullet}")).size(11.8).color(text_muted()));
                    ui.add_space(2.0);
                }
            });

            ui.add_space(6.0);

            // 2. Quick Actions (Guided Tours & Manuals)
            card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new("Guided Tours & Full Manual")
                        .size(12.5)
                        .strong()
                        .color(text_primary()),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(
                            RichText::new("▶ Downloads Tour")
                                .size(11.5)
                                .strong()
                                .color(accent_cyan()),
                        )
                        .clicked()
                    {
                        action = HelpAction::StartTour(TourTrack::DownloadsOrganizer);
                    }
                    if ui
                        .button(
                            RichText::new("🎧 DJ Tag-Only Tour")
                                .size(11.5)
                                .strong()
                                .color(accent_emerald()),
                        )
                        .clicked()
                    {
                        action = HelpAction::StartTour(TourTrack::DjTagOnly);
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(RichText::new("📖 Open PDF Manual").size(11.5).color(accent_orange()))
                        .on_hover_text("Opens MuzJetter-User-Manual.pdf (local or online)")
                        .clicked()
                    {
                        open_pdf_manual();
                    }
                    if ui
                        .button(RichText::new("🌐 Online Guide").size(11.5).color(accent_purple()))
                        .on_hover_text(ONLINE_MANUAL_URL)
                        .clicked()
                    {
                        open_online_manual();
                    }
                });
            });

            ui.add_space(6.0);

            // 3. Searchable Manual Topics
            ui.horizontal(|ui| {
                ui.label(RichText::new("Search Manual:").size(12.0).color(text_muted()));
                ui.add(
                    egui::TextEdit::singleline(&mut state.search)
                        .hint_text("rekordbox, serato, errored, e, bpm...")
                        .desired_width(180.0),
                );
                if !state.search.is_empty() && ui.small_button("✕").clicked() {
                    state.search.clear();
                }
            });
            ui.add_space(4.0);

            let matches = help_topics_matching(&state.search);
            ScrollArea::vertical()
                .id_salt("context_help_topics_scroll")
                .show(ui, |ui| {
                    if matches.is_empty() {
                        ui.label(
                            RichText::new("No matching help topics. Try 'rekordbox', 'tag', 'zip', or 'flac'.")
                                .size(12.0)
                                .color(text_muted()),
                        );
                    } else {
                        for topic in matches {
                            egui::CollapsingHeader::new(
                                RichText::new(topic.title).size(12.2).strong().color(text_primary()),
                            )
                            .id_salt(("help_topic", topic.id))
                            .default_open(!state.search.trim().is_empty())
                            .show(ui, |ui| {
                                status_pill(ui, topic.category, accent_pink());
                                ui.add_space(3.0);
                                ui.label(RichText::new(topic.body).size(11.8).color(text_muted()));
                            });
                        }
                    }
                });
        });

    action
}

pub fn render_tour_overlay(
    ctx: &egui::Context,
    anchors: &TourAnchors,
    in_place_mode: bool,
    state: &mut HelpViewState,
) -> HelpAction {
    let Some(mut tour) = state.active_tour else {
        return HelpAction::None;
    };

    let steps = tour.track.steps();
    if steps.is_empty() {
        state.active_tour = None;
        return HelpAction::MarkTourFinished;
    }

    // If running DownloadsOrganizer tour while already in DJ Tag-Only mode, skip ZipCleanup step automatically
    if in_place_mode
        && tour.track == TourTrack::DownloadsOrganizer
        && steps
            .get(tour.step)
            .is_some_and(|s| s.target_tab == Some(ActiveTab::ZipCleanup))
    {
        if tour.step + 1 < steps.len() {
            tour.step += 1;
        } else {
            state.active_tour = None;
            return HelpAction::MarkTourFinished;
        }
    }

    let step_idx = tour.step.min(steps.len() - 1);
    let current = steps[step_idx];
    let total = steps.len();

    let mut action = HelpAction::None;
    let mut close_tour = false;
    let mut go_next = false;
    let mut go_prev = false;

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close_tour = true;
    } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::Enter)) {
        go_next = true;
    } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
        go_prev = true;
    }

    let screen = ctx.screen_rect();
    let dim_color = Color32::from_rgba_unmultiplied(8, 10, 16, 172);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("tour_spotlight_dim"),
    ));

    let spotlight_rect = anchors.get(current.anchor).map(|r| r.expand(6.0).intersect(screen));
    if let Some(spot) = spotlight_rect {
        // Paint 4 surrounding backdrop bands so the live highlighted widget shines clearly.
        if spot.top() > screen.top() {
            painter.rect_filled(
                egui::Rect::from_min_max(screen.min, egui::pos2(screen.max.x, spot.top())),
                0.0,
                dim_color,
            );
        }
        if spot.bottom() < screen.bottom() {
            painter.rect_filled(
                egui::Rect::from_min_max(egui::pos2(screen.min.x, spot.bottom()), screen.max),
                0.0,
                dim_color,
            );
        }
        if spot.left() > screen.left() {
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(screen.left(), spot.top()),
                    egui::pos2(spot.left(), spot.bottom()),
                ),
                0.0,
                dim_color,
            );
        }
        if spot.right() < screen.right() {
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(spot.right(), spot.top()),
                    egui::pos2(screen.right(), spot.bottom()),
                ),
                0.0,
                dim_color,
            );
        }

        let t = ctx.input(|i| i.time);
        let pulse = ((t * 4.5).sin() * 0.5 + 0.5) as f32;
        let accent = match tour.track {
            TourTrack::DownloadsOrganizer => accent_cyan(),
            TourTrack::DjTagOnly => accent_emerald(),
        };
        let glow_alpha = (150.0 + pulse * 105.0) as u8;
        let stroke_col = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), glow_alpha);
        painter.rect_stroke(
            spot,
            egui::Rounding::same(10.0),
            egui::Stroke::new(2.5_f32, stroke_col),
        );
        ctx.request_repaint_after(Duration::from_millis(60));
    } else {
        painter.rect_filled(screen, 0.0, dim_color);
    }

    let card_width = 390.0_f32.min((screen.width() - 24.0).max(260.0));
    let est_card_height = 225.0_f32;
    let card_pos = if let Some(spot) = spotlight_rect {
        let mut x = spot.left().clamp(screen.left() + 12.0, (screen.right() - card_width - 12.0).max(12.0));
        if spot.height() > screen.height() * 0.55 {
            // Large region spotlight: anchor neatly near top-right inside screen
            x = (spot.right() - card_width - 14.0).clamp(screen.left() + 12.0, (screen.right() - card_width - 12.0).max(12.0));
            egui::pos2(x, (spot.top() + 16.0).min((screen.bottom() - est_card_height - 12.0).max(12.0)))
        } else if spot.bottom() + 12.0 + est_card_height <= screen.bottom() {
            egui::pos2(x, spot.bottom() + 12.0)
        } else if spot.top() - 12.0 - est_card_height >= screen.top() {
            egui::pos2(x, (spot.top() - 12.0 - est_card_height).max(screen.top() + 12.0))
        } else {
            egui::pos2(x, (screen.center().y - est_card_height * 0.5).max(12.0))
        }
    } else {
        egui::pos2(
            (screen.center().x - card_width * 0.5).max(12.0),
            (screen.center().y - est_card_height * 0.5).max(12.0),
        )
    };

    egui::Area::new(egui::Id::new("tour_spotlight_card"))
        .order(egui::Order::Tooltip)
        .fixed_pos(card_pos)
        .constrain(true)
        .show(ctx, |ui| {
            let border_accent = match tour.track {
                TourTrack::DownloadsOrganizer => accent_cyan(),
                TourTrack::DjTagOnly => accent_emerald(),
            };
            egui::Frame::none()
                .fill(bg_surface())
                .stroke(egui::Stroke::new(2.0_f32, border_accent))
                .rounding(egui::Rounding::same(10.0))
                .inner_margin(egui::Margin::same(14.0))
                .shadow(egui::epaint::Shadow {
                    offset: egui::vec2(0.0, 8.0),
                    blur: 20.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(180),
                })
                .show(ui, |ui| {
                    ui.set_width(card_width);
                    ui.horizontal(|ui| {
                        status_pill(ui, tour.track.label(), border_accent);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("Step {} / {total}", step_idx + 1))
                                    .size(11.5)
                                    .strong()
                                    .color(text_muted()),
                            );
                        });
                    });

                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(current.title)
                            .size(15.0)
                            .strong()
                            .color(text_primary()),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(current.body).size(12.5).color(text_primary()));

                    if let Some(tip) = current.tip {
                        ui.add_space(6.0);
                        egui::Frame::none()
                            .fill(bg_elevated())
                            .stroke(egui::Stroke::new(1.0_f32, border_subtle()))
                            .rounding(egui::Rounding::same(6.0))
                            .inner_margin(egui::Margin::same(7.0))
                            .show(ui, |ui| {
                                ui.label(RichText::new(tip).size(11.3).color(accent_amber()));
                            });
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.small_button("Skip (Esc)").clicked() {
                            close_tour = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let is_last = step_idx + 1 >= total;
                            let next_lbl = if is_last { "✓ Finish" } else { "Next →" };
                            let next_btn = egui::Button::new(
                                RichText::new(next_lbl)
                                    .strong()
                                    .color(best_text_on_fill(border_accent)),
                            )
                            .fill(border_accent);
                            if ui.add(next_btn).clicked() {
                                go_next = true;
                            }
                            if step_idx > 0 && ui.button("← Back").clicked() {
                                go_prev = true;
                            }
                        });
                    });
                });
        });

    if close_tour {
        state.active_tour = None;
        action = HelpAction::MarkTourFinished;
    } else if go_next {
        if step_idx + 1 >= total {
            state.active_tour = None;
            action = HelpAction::MarkTourFinished;
        } else {
            let mut next_step = step_idx + 1;
            if in_place_mode
                && tour.track == TourTrack::DownloadsOrganizer
                && steps[next_step].target_tab == Some(ActiveTab::ZipCleanup)
                && next_step + 1 < total
            {
                next_step += 1;
            }
            tour.step = next_step;
            state.active_tour = Some(tour);
        }
    } else if go_prev && step_idx > 0 {
        let mut prev_step = step_idx - 1;
        if in_place_mode
            && tour.track == TourTrack::DownloadsOrganizer
            && steps[prev_step].target_tab == Some(ActiveTab::ZipCleanup)
            && prev_step > 0
        {
            prev_step -= 1;
        }
        tour.step = prev_step;
        state.active_tour = Some(tour);
    } else {
        tour.step = step_idx;
        state.active_tour = Some(tour);
    }

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guided_tours_and_help_topics_are_populated_and_searchable() {
        assert!(!DOWNLOADS_TOUR_STEPS.is_empty());
        assert!(!DJ_TAG_ONLY_TOUR_STEPS.is_empty());
        for step in DOWNLOADS_TOUR_STEPS.iter().chain(DJ_TAG_ONLY_TOUR_STEPS.iter()) {
            assert!(!step.title.trim().is_empty());
            assert!(!step.body.trim().is_empty());
        }

        assert!(HELP_TOPICS.len() >= 15);
        for topic in HELP_TOPICS {
            assert!(!topic.title.trim().is_empty());
            assert!(!topic.body.trim().is_empty());
        }

        assert!(!help_topics_matching("rekordbox").is_empty());
        assert!(!help_topics_matching("serato").is_empty());
        assert!(!help_topics_matching("errored").is_empty());
        assert!(!help_topics_matching("flac").is_empty());
        assert!(!help_topics_matching("suno").is_empty());
        assert_eq!(help_topics_matching("").len(), HELP_TOPICS.len());
    }
}
