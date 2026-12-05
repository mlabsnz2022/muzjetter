<p align="center">
  <img src="docs/logo.png" alt="MuzJetter Logo" width="480" />
</p>

# MuzJetter

Native pure-Rust Windows desktop app for automatically watching, extracting, deduplicating, and genre-sorting MP3 and WAV music downloads.

> [!WARNING]
> **Important - Read Before Using:** MuzJetter is **NOT** a replacement for Rekordbox, Serato, Traktor, Engine DJ, VirtualDJ, or Apple Music.
> It is built strictly as an **incoming Downloads staging & classification tool**. By default, loose audio tracks in your Watch Folder are **moved** into genre subfolders inside the Output Folder. **Do NOT point the Watch Folder at an existing indexed music library** unless you enable **Copy Mode** (Settings → Copy loose audio files), use **Dry Run**, or are comfortable relocating/re-finding all moved tracks inside your DJ software afterward. **Use at your own risk and always back up important libraries.**

## Website & Download

- **Project Website:** https://mlabsnz2022.github.io/muzjetter/
- **Direct Download:** Grab the standalone Windows x64 executable (`muzjetter.exe`) or ZIP package from the [Releases page](https://github.com/mlabsnz2022/muzjetter/releases/latest). Single binary, zero Python or external runtime dependencies required.

## Screenshots

### ZIP Cleanup & Overview
![MuzJetter ZIP Cleanup](docs/screenshot.jpg)

### Library View (`LIBRARY`, Inline Player, Bulk Genre & DB Rescan)
![MuzJetter Library](docs/screenshot-library.jpg)

### Phase 2: Re-genre Lab (Local ONNX AI Genre Analysis)
![MuzJetter Re-genre Lab](docs/screenshot-regene.jpg)

### AI-Generated Music Detector (Local ONNX Fakeprint Analysis)
![MuzJetter AI Detector](docs/screenshot-ai-detector.jpg)

## Features

- **Recursive Audio & ZIP Discovery:** Scans a user-selected watch folder, all subfolders, and `.zip` archives for `.mp3` and `.wav` files (with Zip-Slip protection and automatic recursion exclusion).
- **Multi-Tier Genre Detection:** Reads `ID3v2`, `ID3v1`, and `APEv2` tags on MP3s as well as `RIFF INFO` and embedded `ID3v2` chunks on WAVs (`lofty`), with fallback through tag comments, filenames, parent folder names, and enclosing ZIP names. Supports customizable genre aliases and Windows-safe folder names.
- **Unclassified & Duplicate Routing:**
  - Tracks whose genre cannot be determined are placed in `<Output>\UNKNOWN` (with live type-to-autocomplete genre reassignment in the GUI).
  - Duplicate tracks are routed to `<Output>\DUPES` using **Size + BLAKE3** verification by default (with an optional **Strict Size-Only** mode in Settings).
- **Smart ZIP Classification & Verified Extraction (`SAMPLEPACKS`, `APPS`, Music):**
  - Music-track ZIPs extract audio entries, verify byte size and `CRC32`, and sort tracks by genre.
  - Sample-pack ZIPs (short sequential samples/loops, MIDI/presets) automatically extract into `<Output>\SAMPLEPACKS\<PackName>\`.
  - Application/audio-plugin ZIPs (`.exe`, `.msi`, `.vst3`, `.vst`, `.clap`, `.dll`, etc.) automatically extract into `<Output>\APPS\<AppName>\`.
  - All verified ZIPs are queued in **ZIP Cleanup** for user confirmation (multi-select checkboxes with **Windows Recycle Bin** deletion by default, plus optional permanent deletion).
- **Persistent Per-Source-Folder Scan History:** Remembers previously scanned files and ZIPs per watch folder in SQLite so repeat scans and auto-scans ignore already-processed items and only handle newly added or modified files (with a reset option in Settings).
- **Active Download Safety Gate & DJ Library Safety Guard:**
  - Skips partial download extensions (`.crdownload`, `.part`, `.tmp`, `.!ut`, `.!qB`, etc.), checks Windows file locks (`share_mode(0)`), and waits for a configurable settle delay before processing.
  - **4-Layer Existing Library Detector:** Automatically inspects selected Watch Folders for Rekordbox/Serato/Traktor/Engine DJ/VirtualDJ/Mixxx/Apple Music databases, folder markers, embedded Serato/Traktor cue & beatgrid tags, and organized genre subfolders, blocking accidental live moves behind an interactive warning modal with options to pick another folder, switch to **Copy Mode**, or preview in **Dry Run**.
  - **Non-Destructive Copy Mode:** Optional toggle in Settings (and the First-Run Safety Agreement) to **copy** loose audio tracks instead of moving them, keeping source files completely untouched.
- **Hybrid Auto-Watch & Periodic Rescan:** Combines instant filesystem watching with a configurable rescan timer (default 5 minutes).
- **Interactive `LIBRARY` & Built-In Audio Preview:** Sortable columns (`Name`, `Genre`, `Source`, `Size`, `Status`), multi-select Recycle Bin / permanent deletion across all subtabs (`All`, `Sorted`, `UNKNOWN`, `DUPES`), single- or multi-track **Bulk Genre Assignment** with live type-to-autocomplete, optional **Hide `LOOPS` folder** display toggle in Settings, and click-to-play MP3/WAV preview with an inline play/pause + scrub transport bar and selectable Windows audio output device in Settings.
- **Startup & On-Demand Database Rescan:** Automatically verifies track and pending ZIP references on disk at startup (and via the `↻ Rescan DB` button in `LIBRARY` & Settings) to prune externally deleted files and index tracks added directly to the output folder.
- **Native Studio GUI (`eframe` / `egui`):** Live multi-stage progress meters, pulsing new-file detection indicator, drive free-space health gauges with critical auto-pause, Dry Run preview mode, Activity Log, and Undo Last Batch.
- **Phase 2: Re-genre Lab (Local AI Audio Genre Analysis):**
  - 100% pure-Rust local ONNX audio genre inference (`symphonia` + `rustfft` + `tract-onnx`) using `discogs-effnet-bsdynamic-1.onnx` (400 Discogs music styles mapped cleanly to genre folders).
  - 1-click ~18 MB model download directly into `%APPDATA%\MuzJetter\config\models\`.
  - Human-in-the-loop review tab with scope filtering (`UNKNOWN` / `Sorted` / `All`), confidence threshold control, inline audio preview + scrub bar, `Approve` / `Override` / `Keep` decisions, and safe ID3v2 / RIFF INFO tag rewriting + folder relocation.
- **AI-Generated Music Detector (`AI Detector` tab + `LIBRARY` badges):**
  - 100% pure-Rust local ONNX spectral fakeprint analysis (`lofcz/ai-music-detector`, ISMIR 2025, targeting Suno ≤ v5 & Udio ≤ v1.5) with Hann-windowed sinc resampling (`torchaudio` parity) and 1-click ~15 KB model download into `%APPDATA%\MuzJetter\config\models\`.
  - Combines audio spectrum peak evidence with word-boundary metadata tag-hint inspection (matching generator names like `Suno` / `Udio` without false positives on words like `Studio`).
  - Filterable results (`Likely AI` / `Uncertain` / `Likely Human`), compact `AI XX%` status badges in `LIBRARY`, inline click-to-play preview + scrub bar, and bulk actions (**Move to `AI_GENERATED`**, **Windows Recycle Bin**, or **Permanent Delete**).

## Workspace Layout

```text
MuzJetter/
├── Cargo.toml
├── crates/
│   ├── muz-core/   # Headless engine: scanning, metadata, genre rules, dedupe, ZIP verification, ONNX Re-genre & AI Detection, SQLite catalog, watcher
│   └── muz-gui/    # Pure-Rust native Windows GUI (eframe/egui)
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
```

## License

MuzJetter is free and open-source software licensed under the **GNU General Public License v3.0 (GPLv3)**. See [LICENSE](LICENSE) for the full license text.

### Optional Third-Party ONNX Models

Neither ONNX model is bundled in this repository or in `muzjetter.exe`. Both are optional features downloaded on demand at runtime from their upstream sources:

- **Re-genre Lab (`discogs-effnet-bsdynamic-1.onnx` & taxonomy JSON):** Pretrained [Essentia Discogs-EffNet](https://essentia.upf.edu/models.html) weights published by MTG-UPF under **CC BY-NC-SA 4.0** (non-commercial model weights).
- **AI-Generated Music Detector (`ai_music_detector.onnx`):** Published by [lofcz/ai-music-detector](https://github.com/lofcz/ai-music-detector) under the **MIT License**.
