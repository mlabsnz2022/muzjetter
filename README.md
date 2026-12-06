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
- `docs/screenshot-dj-tag-only.jpg` - DJ Tag-Only mode top bar (`Files Never Moved`) + `Untagged` filter in `LIBRARY`
- `docs/screenshot-edit-tags.jpg` - Multi-field `Edit Audio Tags (In-Place)` modal (`E`)
- `docs/screenshot-set-builder.jpg` - `Set / Playlist Builder` side panel & export options
- `docs/screenshot-guided-tour.jpg` - Live interactive Spotlight Tour & `Context Help (F1)` drawer
- `docs/screenshot-settings.jpg` - Multi-Library Profiles, Audio Device selector & Genre Aliases

## Key Features

- **5 DJ Audio Formats Across the Entire App:** Full scanning, inline audio playback, ONNX analysis, and tag reading/writing for **MP3, WAV, FLAC, AIFF (`.aiff`/`.aif`), and M4A (AAC/ALAC)**.
- **DJ Tag-Only Mode (`InPlaceTagger`):**
  - 1-click mode toggle (plus automatic 1-click rescue inside the 4-layer DJ Library Safety Warning modal).
  - Read-only library indexing by true embedded genre tags (without folder-name bias), automatically skipping `_Serato_`, `_Serato_Backup`, `PIONEER`, and `Engine Library` folders and marking missing tags as **Untagged**.
  - Engine-level block on moving/renaming files or running Organizer/ZIP extraction while in DJ Tag-Only mode.
  - Preserves cover artwork, Serato `GEOB` cue/beatgrid frames, and Traktor `PRIV` frames; writes both `ID3v2` and `RIFF INFO` on WAV files for cross-compatibility across Rekordbox, Serato, Traktor, and Windows Explorer.
- **Multi-Field In-Place Tag Editor (`E`) & Quick Genre Tagging (`G`):**
  - Edit **Genre, Artist, Title, Album, BPM, Key (`InitialKey`), and Comment** on single tracks or in smart Bulk Edit mode (tick only the fields you want to overwrite/clear).
  - Manual genre reassignment writes the updated Genre tag directly into the audio file in both DJ Tag-Only and Downloads Organizer modes.
- **Clean `MUSIC\` Output Structure + 1-Click `Tidy into MUSIC\`:**
  - Sorts tracks into `<Output>\MUSIC\<Genre>\` while isolating utility folders (`SETS`, `DUPES`, `UNKNOWN`, `ERRORED`, `LOOPS`, `AI_GENERATED`, `SAMPLEPACKS`, `APPS`) at the root.
  - Detects legacy root genre folders and migrates/merges them cleanly into `MUSIC\` in 1 click while updating all SQLite catalog and playlist paths.
- **Smart ZIP Verification & Broken ZIP Salvage (`ERRORED\`):**
  - Inspects archives for Music Tracks, Sample Packs (`SAMPLEPACKS\`), Apps/VSTs (`APPS\`), or Ambiguous archives.
  - CRC32-verifies extracted tracks, sanitizes Windows-invalid characters such as `?` (common in Beatport downloads), salvages all readable tracks from damaged/partial ZIPs without stalling other files, and quarantines problematic archives into `<Output>\ERRORED\`.
- **Duplicate Protection & Persistent Scan Ledger:**
  - Routes identical tracks to `<Output>\DUPES\` using **Size + BLAKE3** (or optional **Strict Size-Only**).
  - Tracks processed source files & ZIP entries per watch folder in SQLite, holds active browser downloads (`.crdownload`, `.part`, Windows file locks) until settled, and includes Copy Mode, Dry Run, Undo Last Batch, and **Clear Log**.
- **Crate Prep `LIBRARY`, Inline Audio Player & DJ Set Builder:**
  - Sortable, right-click customizable columns (`Genre`, `BPM`, `Key`, `Duration`, `Format`, `Album`, `Comment`, `Folder`, `Source`, `Size`, `Date Added`, `Status`, `Actions`), multi-select colored genre pills (`Solo` / `Exclude` / `Pin`), and instant search across tags, comments, keys, and folder paths.
  - Full keyboard crate-digging (`W`/`S` or `Up`/`Down`, `Space`, `Enter`, `Left`/`Right`, `0`-`9` needle-drop, optional `Auto-play` and `Needle-drop 25%`, selectable Windows audio device).
  - Integrated **Set Builder** (`P` / right side panel) storing multiple named playlists in SQLite and exporting numbered audio tracks + `.m3u8` into `<Output>\SETS\` or any USB/CDJ folder.
- **Offline ONNX Re-genre Lab & AI-Generated Music Detector:**
  - **Re-genre Lab:** Pure-Rust Discogs-EffNet400 (~18 MB download) analyzes audio locally with human-in-the-loop `Approve` / `Override` / `Keep` (relocates + tags in Organizer mode; writes tags in place in DJ Tag-Only mode).
  - **AI Detector:** Pure-Rust ISMIR 2025 spectral deconvolution fakeprint ONNX model (~15 KB download) + word-boundary tag hints to spot Suno / Udio tracks (`Likely AI` / `Uncertain` / `Likely Human`), with **Move to `AI_GENERATED`** (Organizer) or **Tag Comment `[AI?]`** (DJ Tag-Only).
- **Live Interactive Onboarding Tours, Context-Aware Help (`F1`) & Multi-Library Profiles:**
  - Tailored 60-second **Downloads Organizer Tour** and **DJ Tag-Only Tour** highlighting live controls on screen, searchable **`❓ Context Help (F1)`** drawer, and isolated per-folder SQLite library profiles.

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
