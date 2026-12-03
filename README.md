# MuzJetter2

Native pure-Rust Windows desktop app for automatically watching, extracting, deduplicating, and genre-sorting MP3 and WAV music downloads.

![MuzJetter2 Screenshot](docs/screenshot.jpg)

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
- **Active Download Safety Gate:** Skips partial download extensions (`.crdownload`, `.part`, `.tmp`, `.!ut`, `.!qB`, etc.), checks Windows file locks (`share_mode(0)`), and waits for a configurable settle delay before processing.
- **Hybrid Auto-Watch & Periodic Rescan:** Combines instant filesystem watching with a configurable rescan timer (default 5 minutes).
- **Interactive `LIBRARY` & Built-In Audio Preview:** Sortable columns (`Name`, `Genre`, `Source`, `Size`, `Status`), multi-select Recycle Bin / permanent deletion across all subtabs (`All`, `Sorted`, `UNKNOWN`, `DUPES`), and click-to-play MP3/WAV preview with an inline play/pause + scrub transport bar and selectable Windows audio output device in Settings.
- **Native Studio GUI (`eframe` / `egui`):** Live multi-stage progress meters, pulsing new-file detection indicator, drive free-space health gauges with critical auto-pause, Dry Run preview mode, Activity Log, and Undo Last Batch.
- **Phase 2 Ready ("Re-genre Lab"):** Includes `muz_core::GenreAnalyzer` and SQLite `regene_proposals` scaffolding for future local audio-content genre analysis and human-reviewed re-tagging.

## Workspace Layout

```text
MuzJetter2/
├── Cargo.toml
├── crates/
│   ├── muz-core/   # Headless engine: scanning, metadata, genre rules, dedupe, ZIP verification, SQLite catalog, watcher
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
.\target\release\muzjetter2.exe
```
