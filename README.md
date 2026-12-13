<p align="center">
  <img src="docs/logo.png" alt="MuzJetter Logo" width="480" />
</p>

# MuzJetter

Native pure-Rust Windows desktop app for DJs and music producers: organize incoming **MP3, WAV, FLAC, AIFF, and M4A** downloads, edit ID3/audio tags safely **in place** inside existing Rekordbox / Serato / Traktor / Engine DJ / VirtualDJ libraries, fix genres locally via ONNX audio AI, detect AI-generated tracks, and export numbered DJ sets.

> [!NOTE]
> **Two Purpose-Built Workflows:**
> - **🎵 Sort Downloads / 📦 Packs & Apps (Downloads Organizer Mode):** Built for incoming download folders. Extracts & CRC32-verifies ZIPs, deduplicates via BLAKE3, and sorts tracks into `<Output>\MUSIC\<Genre>\` while separating `SETS`, `DUPES`, `UNKNOWN`, `ERRORED`, `LOOPS`, `AI_GENERATED`, `SAMPLEPACKS`, and `APPS` at the root.
> - **🎧 DJ Tag-Only Mode (In-Place Editor for Existing DJ Libraries):** Built for existing **Rekordbox, Serato, Traktor, Engine DJ, and VirtualDJ** folders. Scans read-only and updates embedded audio tags **IN PLACE** while keeping file locations untouched and preserving Serato `GEOB` cues, Traktor `PRIV` frames, and cover artwork.

> [!WARNING]
> **Important Organizer Safety Note:** In **Downloads Organizer Mode**, loose audio tracks in your Watch Folder are **moved** into `<Output>\MUSIC\<Genre>\` by default. Never point an Organizer Watch Folder at an indexed DJ library unless you switch to **🎧 DJ Tag-Only Mode** (offered automatically with 1 click if DJ markers are detected), enable **Copy Mode**, or preview in **Dry Run**.

## Website, Download & User Manual

- **Project Website:** https://mlabsnz2022.github.io/muzjetter/
- **Online User Manual:** [docs/manual.html](docs/manual.html) ([Read Online](https://mlabsnz2022.github.io/muzjetter/manual.html))
- **Downloadable PDF Manual:** [docs/MuzJetter-User-Manual.pdf](docs/MuzJetter-User-Manual.pdf) ([Direct PDF Download](https://mlabsnz2022.github.io/muzjetter/MuzJetter-User-Manual.pdf))
- **Direct App Download:** Grab the standalone Windows x64 executable (`muzjetter.exe`) or ZIP bundle (which includes the PDF manual) from the [Releases page](https://github.com/mlabsnz2022/muzjetter/releases/latest). Single binary, zero Python or external runtime dependencies required.

## Screenshots

### Dashboard (`MUSIC\` Genres, Separated Output Buckets & Activity Log)
![MuzJetter Dashboard](docs/screenshot-dashboard.jpg)

### ZIP Cleanup & CRC32 Verification Queue
![MuzJetter ZIP Cleanup](docs/screenshot.jpg)

### DUPES & UNKNOWN Triage (`LIBRARY`)
![MuzJetter Dupes and Unknown](docs/screenshot-dupes-unknown.jpg)

### Library View (`LIBRARY`, Inline Player, Genre Pills & DB Rescan)
![MuzJetter Library](docs/screenshot-library.jpg)

### Phase 2: Re-genre Lab (Local ONNX AI Genre Analysis)
![MuzJetter Re-genre Lab](docs/screenshot-regene.jpg)

### AI-Generated Music Detector (Local ONNX Fakeprint Analysis)
![MuzJetter AI Detector](docs/screenshot-ai-detector.jpg)

### Planned Screenshots (Drop Files in `docs/` to Auto-Embed in Website & Manual)
- `docs/screenshot-sonic-map.jpg` - Interactive **Sonic Map** (`Sonic Galaxy`, `Sound Axes`, Top 10 Sonic Neighbors, `BPM Lock` & **Active Playlist `#1..#N` Journey Overlay**)
- `docs/screenshot-regene-power.jpg` - Re-genre Lab **Quick-Assign Pills**, `All Library Tracks` toggle + Genre dropdown, **Metadata Columns/Sort**, & live Apply progress bar
- `docs/screenshot-undo-history.jpg` - **50-Step Undo / Redo** & jumpable `Action History` popover
- `docs/screenshot-genre-families.jpg` - Dashboard **Editable Genre Families**, `Similar` duplicate detector & folder merge progress
- `docs/screenshot-themes-icons.jpg` - **Colored Vector Icon Nav Bar & UI Icons**, **High-Contrast Playhead Scrubber**, **8 Color Themes** & custom button accent Settings
- `docs/screenshot-dj-tag-only.jpg` - DJ Tag-Only mode top bar (`Files Never Moved`) + `Untagged` filter in `LIBRARY`
- `docs/screenshot-edit-tags.jpg` - Multi-field `Edit Audio Tags (In-Place)` modal (`E`)
- `docs/screenshot-set-builder.jpg` - **Pro DJ Set / Playlist Builder** (`Tracks` / colored `Playlists` overview, drag-reorder, custom swatches, Camelot/Smart Flow sorting & export options)
- `docs/screenshot-guided-tour.jpg` - Live interactive Spotlight Tour & `Context Help (F1)` drawer
- `docs/screenshot-settings.jpg` - **Left-Sidebar Searchable Settings**, Multi-Library Profiles, Audio Device selector & Genre Aliases

## Key Features

- **5 DJ Audio Formats Across the Entire App:** Full scanning, inline audio playback, ONNX analysis, and tag reading/writing for **MP3, WAV, FLAC, AIFF (`.aiff`/`.aif`), and M4A (AAC/ALAC)**.
- **DJ Tag-Only Mode (`InPlaceTagger`):**
  - 1-click mode toggle (plus automatic 1-click rescue inside the 4-layer DJ Library Safety Warning modal).
  - Read-only library indexing by true embedded genre tags (without folder-name bias), automatically skipping `_Serato_`, `_Serato_Backup`, `PIONEER`, and `Engine Library` folders and marking missing tags as **Untagged**.
  - Engine-level block on moving/renaming files or running Organizer/ZIP extraction while in DJ Tag-Only mode.
  - Preserves cover artwork, Serato `GEOB` cue/beatgrid frames, and Traktor `PRIV` frames; writes both `ID3v2` and `RIFF INFO` on WAV files for cross-compatibility across Rekordbox, Serato, Traktor, and Windows Explorer.
- **Interactive Sonic Map (`Sound Map`, Key `3`):**
  - Pure-Rust **Elemental Audio DNA** (Sub-Bass, Bass Body, Kick Punch, Energy, Air & Shimmer, Organic vs. Electronic, Major/Minor brightness, onset BPM, Camelot Key) fused optionally with Discogs-EffNet400 subcultures.
  - Switch between **Sonic Galaxy** and **Sound Axes** lenses, color by `Sonic Energy`, `Genre`, `BPM Heatmap`, or `Key Match`, enable **Hover Audition**, inspect **Top 10 Sonic Neighbors**, narrow by **BPM Lock** / **Harmonic Key Match**, overlay your **Active Playlist `#1..#N` Journey**, **Shift+Drag Lasso** to Set Builder, or use full DJ right-click actions.
- **50-Step Undo, Redo & Action History (`Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z`):**
  - Top-bar Undo, Redo, and jumpable `History` popover across both Organizer and DJ Tag-Only modes.
  - Reverses and re-applies genre reclassifications, duplicate folder merges, Quick-Assign moves, multi-field tag edits, Re-genre decisions & applies, AI Detector ignores/quarantine moves, and Windows Recycle Bin soft deletes (with direct NTFS `$Recycle.Bin` fallback).
- **Multi-Field In-Place Tag Editor (`E`) & Quick Genre Tagging (`G`):**
  - Edit **Genre, Artist, Title, Album, BPM, Key (`InitialKey`), and Comment** on single tracks or in smart Bulk Edit mode (tick only the fields you want to overwrite/clear).
  - Manual genre reassignment writes the updated Genre tag directly into the audio file in both DJ Tag-Only and Downloads Organizer modes.
- **Clean `MUSIC\` Layout, Editable Genre Families & Duplicate Folder Merge:**
  - Sorts tracks into `<Output>\MUSIC\<Genre>\` while isolating utility folders (`SETS`, `DUPES`, `UNKNOWN`, `ERRORED`, `LOOPS`, `AI_GENERATED`, `SAMPLEPACKS`, `APPS`) at the root, plus 1-click **Tidy into `MUSIC\`**.
  - Customize virtual **Genre Families** on Dashboard/Settings, detect near-duplicate folders via the `Similar` alert, auto-merge punctuation twins on import, and merge folders in 1 click with live progress.
- **Smart ZIP Verification & Broken ZIP Salvage (`ERRORED\`):**
  - Inspects archives for Music Tracks, Sample Packs (`SAMPLEPACKS\`), Apps/VSTs (`APPS\`), or Ambiguous archives.
  - CRC32-verifies extracted tracks, sanitizes Windows-invalid characters such as `?` (common in Beatport downloads), salvages all readable tracks from damaged/partial ZIPs without stalling other files, and quarantines problematic archives into `<Output>\ERRORED\`.
- **Duplicate Protection & Persistent Scan Ledger:**
  - Routes identical tracks to `<Output>\DUPES\` using **Size + BLAKE3** (or optional **Strict Size-Only**).
  - Tracks processed source files & ZIP entries per watch folder in SQLite, holds active browser downloads (`.crdownload`, `.part`, Windows file locks) until settled, and includes Copy Mode, Dry Run, Undo Last Batch, and **Clear Log**.
- **Crate Prep `LIBRARY`, Resilient Audio Player & Pro DJ Set Builder:**
  - Sortable, right-click customizable columns (`Genre`, `BPM`, `Key`, `Duration`, `Format`, `Album`, `Comment`, `Folder`, `Source`, `Size`, `Date Added`, `Status`, `Actions`), multi-select colored genre pills (`Solo` / `Exclude` / `Pin`), and prominent `F3` search across tags, comments, keys, and folder paths.
  - Glitch-free `DeclickSource` scrubbing with a **high-contrast playhead scrubber**, seamless silent virtual-clock recovery when an outboard DAC/audio device disconnects temporarily, **panel-aware keyboard focus** (`Tab` / `F6` switches `Up`/`Down`/`Enter`/`Space`/`Delete` cleanly between main views and Set Builder), configurable needle-drop, continuous autoplay, and **Auto-play Next on Delete**.
  - **Pro DJ Set Builder** (drag tracks straight from Library, Sonic Map, Re-genre Lab, or AI Detector, drag-to-reorder inside sets, spring-loaded `Playlists` hover drops, custom playlist colors via swatches/RGB picker, `Copy`/`Move` between playlists, `Show on Sound Map`, Camelot `Key` & `Smart Flow` sorting, instant `Enter` rename, and numbered `.m3u8` export into `<Output>\SETS\` or USB).
- **Parallel Offline ONNX Re-genre Lab & AI-Generated Music Detector (Full Column Parity):**
  - **Multi-Core Simultaneous Analysis (~33 MB ThinLTO Binary):** Re-genre Lab and AI Detector run multi-threaded workers with cached DSP/sinc kernels, cached ONNX models, batched EffNet inference, and WAL SQLite writes—and both can execute simultaneously with independent per-task `Cancel` buttons.
  - **Re-genre Lab (Key `5`):** Discogs-EffNet400 (~18 MB download) with live streaming proposals, **`All Library Tracks` toggle + Genre filter dropdown**, customizable **Quick-Assign Genre Pill Bar**, right-click **`Use Last Approved`**, full **13-category Metadata Columns & Sorting** (`Sort` / `Columns` menus), `Y`/`K`/`O`/`G` auto-advance, and live **Apply Approved Changes** progress bar.
  - **AI Detector (Key `6`):** ISMIR 2025 spectral deconvolution fakeprint ONNX model (~15 KB download) + tag hints to spot Suno / Udio tracks, hides clean 0% tracks, `Ignore` false positives, full **13-category Metadata Columns & Sorting**, integrated **Set Builder**, **Move to `AI_GENERATED`**, or **Tag Comment `[AI?]`**.
- **Vector Icons Everywhere, 8 Themes, Left-Sidebar Settings & Live Tours (`F1`):**
  - Crisp vector icons across navigation tabs (`1`-`6`), Set Builder controls, audio transport, and action buttons; neutral uncolored context menus; 8 WCAG-checked dark & light themes + custom accent color; Settings organized with a left vertical category sidebar + search; interactive spotlight tours (`F1`); and isolated multi-library profiles.

## Workspace Layout

```text
MuzJetter/
├── Cargo.toml
├── crates/
│   ├── muz-core/   # Headless engine: scanning, metadata/tag IO, genre rules, dedupe, ZIP salvage/verification, ONNX Re-genre & AI Detection, SQLite catalog, watcher
│   └── muz-gui/    # Pure-Rust native Windows GUI (eframe/egui) + Live Spotlight Tours & Context Help
├── docs/           # GitHub Pages site, manual.html, MuzJetter-User-Manual.pdf, and screenshots
└── scripts/        # build-manual-pdf.ps1 (HTML -> PDF manual generator)
```

## Build & Run

Requires the Rust MSVC toolchain (`x86_64-pc-windows-msvc`).

```powershell
# Run unit & integration tests
cargo test --workspace

# Build release executable
cargo build --release

# Launch GUI
.\target\release\muzjetter.exe

# Optional: rebuild PDF manual from docs/manual.html (requires Chrome or Edge)
powershell -ExecutionPolicy Bypass -File scripts\build-manual-pdf.ps1
```

## License

MuzJetter is free and open-source software licensed under the **GNU General Public License v3.0 (GPLv3)**. See [LICENSE](LICENSE) for the full license text.

### Optional Third-Party ONNX Models

Neither ONNX model is bundled in this repository or in `muzjetter.exe`. Both are optional features downloaded on demand at runtime from their upstream sources:

- **Re-genre Lab (`discogs-effnet-bsdynamic-1.onnx` & taxonomy JSON):** Pretrained [Essentia Discogs-EffNet](https://essentia.upf.edu/models.html) weights published by MTG-UPF under **CC BY-NC-SA 4.0** (non-commercial model weights).
- **AI-Generated Music Detector (`ai_music_detector.onnx`):** Published by [lofcz/ai-music-detector](https://github.com/lofcz/ai-music-detector) under the **MIT License**.
