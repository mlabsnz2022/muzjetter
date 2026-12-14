use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::probe::Probe;
use lofty::tag::{Accessor, Tag, TagExt, TagType};
use muz_core::audio_dsp::{
    decode_audio_to_mono_16khz, extract_effnet_mel_patches, extract_fakeprint_features,
    sinc_resample_hann, FAKEPRINT_FEATURES, NUM_MEL_BANDS, PATCH_FRAMES,
};
use muz_core::config::default_genre_aliases;
use muz_core::db::ZipCleanupStatus;
use muz_core::stability::{FileStability, StabilityTracker};
use muz_core::{
    apply_approved_regene_proposals, apply_approved_regene_proposals_with_progress,
    apply_undo_entry, classify_genre_similarity, delete_pending_zips, delete_tracks,
    download_ai_detector_model, download_effnet_model, edit_tracks_tags, find_similar_genre_pairs,
    inspect_ai_tag_hint_from_text, inspect_watch_folder_safety, is_ai_detector_model_installed,
    is_model_installed, is_watch_dir_acknowledged, keep_pending_zips, map_discogs_label,
    match_existing_genre_on_import, merge_genre_folder, move_tracks_to_ai_folder, normalize_db_path,
    reassign_track_genre, reassign_tracks_genre, reassign_tracks_genre_with_mode,
    rescan_library_database, resolve_ambiguous_zip, run_ai_detection_scan, run_processing_pass,
    run_regene_analysis, run_sonic_map_build, sanitize_windows_folder_name,
    scan_library_duplicates, swap_duplicate_track, undo_last_batch, AiAudioAnalyzer,
    AiTrackAnalysis, AiVerdict, AmbiguousZipPolicy, AppConfig, CatalogDb, DedupeMode,
    DeletedTrackSnapshot, DiscogsEffNetAnalyzer, DuplicateGenreImportPolicy, DuplicateMatchKind,
    FakeprintOnnxAnalyzer, GenreAnalyzer, GenreCount, GenreEngine, GenrePrediction,
    GenreSimilarityKind, ImportGenreMatch, LibraryMode, ReGenreDecision, ReGenreProposal,
    ReGenreScope, RiskLevel, TagEditPatch, TagFieldEdit, TagRestoreScope, TrackFilter, UndoEntry,
    UndoOp, UndoRedoStack, ZipKind, CURRENT_DISCLAIMER_VERSION,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

/// Creates a minimal valid MP3 file (MPEG-1 Layer 3 frame) optionally tagged with ID3v2.
fn write_synthetic_mp3(path: &Path, genre: Option<&str>, artist: Option<&str>, title: Option<&str>, payload_byte: u8) {
    // 1 MPEG1 Layer3 128kbps 44100Hz frame = 417 bytes: header FF FB 90 00 + 413 bytes
    let mut frame = vec![0xFFu8, 0xFB, 0x90, 0x00];
    frame.resize(417, payload_byte);
    let mut file = File::create(path).unwrap();
    // Write 4 frames so lofty probes MPEG comfortably
    for _ in 0..4 {
        file.write_all(&frame).unwrap();
    }
    drop(file);

    if genre.is_some() || artist.is_some() || title.is_some() {
        let mut tag = Tag::new(TagType::Id3v2);
        if let Some(g) = genre {
            tag.set_genre(g.to_string());
        }
        if let Some(a) = artist {
            tag.set_artist(a.to_string());
        }
        if let Some(t) = title {
            tag.set_title(t.to_string());
        }
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }
}

/// Creates a minimal valid RIFF/WAVE PCM file optionally tagged with RIFF INFO.
fn write_synthetic_wav(path: &Path, genre: Option<&str>, payload_byte: u8) {
    let sample_rate: u32 = 44100;
    let channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let data_bytes = vec![payload_byte; 1024];
    let byte_rate = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
    let block_align = channels * (bits_per_sample / 8);

    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    let riff_size = 4 + (8 + 16) + (8 + data_bytes.len() as u32);
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");

    // fmt chunk
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());

    // data chunk
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_bytes.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data_bytes);

    fs::write(path, &wav).unwrap();

    if let Some(g) = genre {
        let mut tag = Tag::new(TagType::RiffInfo);
        tag.set_genre(g.to_string());
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }
}

#[test]
fn genre_engine_aliases_multi_genre_id3v1_and_sanitization() {
    let engine = GenreEngine::new(&default_genre_aliases());

    assert_eq!(engine.resolve_tag_genre("dnb").as_deref(), Some("Drum & Bass"));
    assert_eq!(
        engine.resolve_tag_genre("Electronic; Melodic Techno").as_deref(),
        Some("Melodic Techno")
    );
    assert_eq!(engine.resolve_tag_genre("(18)").as_deref(), Some("Techno"));
    assert_eq!(engine.resolve_tag_genre("Unknown"), None);
    assert_eq!(engine.resolve_tag_genre("Other"), None);

    // Filename & ZIP fallback
    assert_eq!(
        engine
            .extract_from_text("Artist - Midnight Runner [Tech House].wav")
            .as_deref(),
        Some("Tech House")
    );
    assert_eq!(
        engine.extract_from_text("Liquid_DnB_Pack_2026").as_deref(),
        Some("Drum & Bass")
    );

    // Windows filename sanitization
    assert_eq!(
        sanitize_windows_folder_name("Rock: Classic / Hard?*"),
        "Rock- Classic - Hard--"
    );
    assert_eq!(sanitize_windows_folder_name("CON"), "CON_Genre");
    assert_eq!(sanitize_windows_folder_name("NUL."), "NUL_Genre");
}

#[test]
fn stability_tracker_blocks_partial_zero_and_locked_files() {
    let dir = TempDir::new().unwrap();
    let mut tracker = StabilityTracker::new();

    let partial = dir.path().join("track.mp3.crdownload");
    fs::write(&partial, b"abc").unwrap();
    assert_eq!(tracker.check_path(&partial, 0), FileStability::StillDownloading);

    let zero = dir.path().join("empty.mp3");
    fs::write(&zero, b"").unwrap();
    assert_eq!(tracker.check_path(&zero, 0), FileStability::StillDownloading);

    // Windows lock check: open a file with exclusive write handle (no read/write sharing)
    let locked = dir.path().join("downloading.mp3");
    {
        let mut opts = OpenOptions::new();
        opts.create(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0);
        }
        let mut handle = opts.open(&locked).unwrap();
        handle.write_all(b"partial audio bytes").unwrap();

        assert_eq!(
            tracker.check_path(&locked, 0),
            FileStability::StillDownloading
        );
    }

    // Once handle is dropped and settle delay (0s) passes, it becomes Ready
    assert_eq!(tracker.check_path(&locked, 0), FileStability::Ready);
}

#[test]
fn end_to_end_sorting_zips_dupes_unknowns_reassign_and_undo() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Downloads");
    let output_dir = tmp.path().join("SortedMusic");
    fs::create_dir_all(watch_dir.join("Subfolder")).unwrap();

    // 1. Loose MP3 with ID3v2 genre alias ("dnb" -> "Drum & Bass")
    let mp3_dnb = watch_dir.join("alpha.mp3");
    write_synthetic_mp3(&mp3_dnb, Some("dnb"), Some("Artist A"), Some("Alpha"), 0x11);

    // 2. Loose WAV with RIFF INFO genre ("Deep House")
    let wav_house = watch_dir.join("beta.wav");
    write_synthetic_wav(&wav_house, Some("Deep House"), 0x22);

    // 3. Untagged MP3 with no genre hint -> UNKNOWN
    let mp3_unknown = watch_dir.join("mystery_track.mp3");
    write_synthetic_mp3(&mp3_unknown, None, None, None, 0x33);

    // 4. Exact byte-for-byte duplicate of alpha.mp3 inside Subfolder -> DUPES
    let mp3_dupe = watch_dir.join("Subfolder").join("alpha_copy.mp3");
    fs::copy(&mp3_dnb, &mp3_dupe).unwrap();

    // 5. Same size as beta.wav, DIFFERENT bytes -> under SizeAndBlake3 must NOT go to DUPES
    let wav_same_size_diff_content = watch_dir.join("gamma_techno.wav");
    write_synthetic_wav(&wav_same_size_diff_content, Some("Techno"), 0x44);

    // 6. Two ZIP archives containing MP3 + WAV + readme.txt
    let stage_dir = tmp.path().join("zip_stage");
    fs::create_dir_all(&stage_dir).unwrap();
    let z_mp3 = stage_dir.join("pack_track.mp3");
    write_synthetic_mp3(&z_mp3, Some("Melodic Techno"), Some("DJ Z"), Some("Echo"), 0x55);
    let z_wav = stage_dir.join("pack_loop [Trance].wav");
    write_synthetic_wav(&z_wav, None, 0x66);

    let zip1_path = watch_dir.join("PackOne.zip");
    {
        let f = File::create(&zip1_path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("tracks/pack_track.mp3", opts).unwrap();
        zw.write_all(&fs::read(&z_mp3).unwrap()).unwrap();
        zw.start_file("tracks/pack_loop [Trance].wav", opts).unwrap();
        zw.write_all(&fs::read(&z_wav).unwrap()).unwrap();
        zw.start_file("readme.txt", opts).unwrap();
        zw.write_all(b"Thanks for downloading").unwrap();
        zw.finish().unwrap();
    }

    let zip2_path = watch_dir.join("PackTwo_Dubstep.zip");
    {
        let z2_mp3 = stage_dir.join("untitled_banger.mp3");
        write_synthetic_mp3(&z2_mp3, None, None, None, 0x77);
        let f = File::create(&zip2_path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("untitled_banger.mp3", opts).unwrap();
        zw.write_all(&fs::read(&z2_mp3).unwrap()).unwrap();
        zw.finish().unwrap();
    }

    let mut config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        dedupe_mode: DedupeMode::SizeAndBlake3,
        ..Default::default()
    };

    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    // Dry run first: must create nothing on disk
    let dry_summary =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(true), |_| {}).unwrap();
    assert!(dry_summary.dry_run);
    assert!(!output_dir.exists());

    // Real pass
    let summary =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert!(!summary.dry_run);
    assert_eq!(summary.zips_extracted, 2);

    // Check expected destination folders & files
    assert!(output_dir.join("MUSIC").join("Drum & Bass").join("alpha.mp3").exists());
    assert!(output_dir.join("MUSIC").join("Deep House").join("beta.wav").exists());
    assert!(output_dir.join("MUSIC").join("Techno").join("gamma_techno.wav").exists());
    assert!(output_dir.join("UNKNOWN").join("mystery_track.mp3").exists());
    assert!(output_dir.join("DUPES").join("alpha_copy.mp3").exists());
    assert!(output_dir.join("MUSIC").join("Melodic Techno").join("pack_track.mp3").exists());
    assert!(output_dir.join("MUSIC").join("Trance").join("pack_loop [Trance].wav").exists());
    // ZIP2 fell back to ZIP name -> Dubstep!
    assert!(output_dir.join("MUSIC").join("Dubstep").join("untitled_banger.mp3").exists());

    // Loose files were moved (removed from watch_dir), while ZIPs remain awaiting confirmation
    assert!(!mp3_dnb.exists());
    assert!(!wav_house.exists());
    assert!(zip1_path.exists());
    assert!(zip2_path.exists());

    // Pending ZIP queue should have 2 entries, including readme.txt noted on PackOne.zip
    let pending = db.list_pending_zips().unwrap();
    assert_eq!(pending.len(), 2);
    let pack1 = pending.iter().find(|z| z.zip_path.ends_with("PackOne.zip")).unwrap();
    assert_eq!(pack1.extracted_count, 2);
    assert_eq!(pack1.verified_count, 2);
    assert_eq!(pack1.non_audio_files, vec!["readme.txt".to_string()]);

    // Rescan must NOT re-extract already processed ZIPs
    let rescan_summary =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(rescan_summary.zips_extracted, 0);

    // Multi-select delete both ZIPs at once (permanent=true in temp test so Recycle Bin stays clean)
    let all_zip_ids: Vec<i64> = pending.iter().map(|z| z.id).collect();
    let del_results = delete_pending_zips(&db, &all_zip_ids, true);
    assert_eq!(del_results.len(), 2);
    assert!(del_results.iter().all(|r| r.success));
    assert!(!zip1_path.exists());
    assert!(!zip2_path.exists());
    assert!(db.list_pending_zips().unwrap().is_empty());

    // Manual reassign of UNKNOWN track -> Synthwave
    let unknowns = db
        .list_tracks(TrackFilter::Unknown, "", None, 50)
        .unwrap();
    assert_eq!(unknowns.len(), 1);
    let reassigned_path =
        reassign_track_genre(&db, &output_dir, unknowns[0].id, "Synthwave").unwrap();
    assert!(reassigned_path.exists());
    assert!(!output_dir.join("UNKNOWN").join("mystery_track.mp3").exists());

    // Test keep_pending_zips API + StrictSizeOnly mode on a new batch
    config.dedupe_mode = DedupeMode::StrictSizeOnly;
    let same_size_new = watch_dir.join("different_bytes_same_size.mp3");
    write_synthetic_mp3(&same_size_new, Some("House"), Some("X"), Some("Y"), 0x99);
    // Match exact byte size of untagged WAV `pack_loop [Trance].wav` with different payload bytes
    let strict_wav = watch_dir.join("strict_size_dupe [House].wav");
    write_synthetic_wav(&strict_wav, None, 0x88);
    assert_eq!(
        fs::metadata(&strict_wav).unwrap().len(),
        fs::metadata(
            output_dir
                .join("MUSIC")
                .join("Trance")
                .join("pack_loop [Trance].wav")
        )
        .unwrap()
        .len()
    );
    let s2 = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {})
        .unwrap();
    assert_eq!(s2.dupe_count, 1);
    assert!(output_dir
        .join("DUPES")
        .join("strict_size_dupe [House].wav")
        .exists());

    // Undo last batch restores loose files moved in that batch
    let restored = undo_last_batch(&db).unwrap();
    assert_eq!(restored, 2);
    assert!(same_size_new.exists());
    assert!(strict_wav.exists());

    // Verify keep_pending_zips marks Kept cleanly
    let fake_id = db
        .upsert_pending_zip(Path::new("C:\\nonexistent.zip"), 10, 1, 1, 1, &[], &[])
        .unwrap();
    keep_pending_zips(&db, &[fake_id]).unwrap();
    assert_eq!(
        db.get_pending_zip_by_id(fake_id).unwrap().unwrap().status,
        ZipCleanupStatus::Kept
    );
}

#[test]
fn subsequent_scans_skip_already_scanned_files_and_only_process_new_additions() {
    let tmp = TempDir::new().unwrap();
    let watch_a = tmp.path().join("WatchA");
    let watch_b = tmp.path().join("WatchB");
    let output_dir = tmp.path().join("Sorted");
    fs::create_dir_all(watch_a.join("Sub")).unwrap();
    fs::create_dir_all(&watch_b).unwrap();

    // Initial ZIP + loose file in WatchA
    let stage = tmp.path().join("stage");
    fs::create_dir_all(&stage).unwrap();
    let zip_track = stage.join("initial_zip_track.mp3");
    write_synthetic_mp3(&zip_track, Some("Techno"), Some("A"), Some("One"), 0x10);

    let zip_a = watch_a.join("InitialPack.zip");
    {
        let f = File::create(&zip_a).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("initial_zip_track.mp3", opts).unwrap();
        zw.write_all(&fs::read(&zip_track).unwrap()).unwrap();
        zw.finish().unwrap();
    }

    let loose_a = watch_a.join("Sub").join("initial_loose.mp3");
    write_synthetic_mp3(&loose_a, Some("House"), Some("B"), Some("Two"), 0x20);

    let mut config = AppConfig {
        watch_dir: Some(watch_a.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        dedupe_mode: DedupeMode::SizeAndBlake3,
        ..Default::default()
    };

    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    // First scan processes both
    let s1 = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(s1.sorted_count, 2);
    assert_eq!(s1.dupe_count, 0);
    assert_eq!(s1.zips_extracted, 1);

    // Simulate a loose file still existing in WatchA (e.g. restored or read-only copy at original path)
    // alongside the un-deleted ZIP InitialPack.zip
    fs::copy(
        output_dir
            .join("MUSIC")
            .join("House")
            .join("initial_loose.mp3"),
        &loose_a,
    )
    .unwrap();
    // Preserve exact mtime by updating scanned ledger only if mtime changed? Wait:
    // If copied back with current mtime, let's check what happens when mtime is recorded vs unchanged:
    // Actually, for a file whose mtime didn't change (like the un-deleted ZIP or an untouched file),
    // record_scanned_source_file already stored its exact size+mtime. Let's also record loose_a's
    // current mtime or test the un-deleted ZIP + an untouched file recorded in scanned_source_files:
    let loose_meta = fs::metadata(&loose_a).unwrap();
    let loose_mtime = loose_meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    db.record_scanned_source_file(
        &watch_a,
        &loose_a,
        "loose_audio",
        loose_meta.len(),
        loose_mtime,
        "processed",
        None,
    )
    .unwrap();

    // Second scan on WatchA must skip BOTH InitialPack.zip and initial_loose.mp3, creating 0 dupes!
    let s2 = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(s2.sorted_count, 0);
    assert_eq!(s2.dupe_count, 0);
    assert_eq!(s2.zips_extracted, 0);
    assert_eq!(s2.skipped_already_scanned, 2);
    assert!(!output_dir.join("DUPES").exists());

    // Now add ONE new loose file in a subfolder and ONE new ZIP in WatchA
    let new_loose = watch_a.join("Sub").join("brand_new.wav");
    write_synthetic_wav(&new_loose, Some("Trance"), 0x30);
    let new_zip_track = stage.join("brand_new_from_zip.mp3");
    write_synthetic_mp3(&new_zip_track, Some("Dubstep"), Some("C"), Some("Three"), 0x40);
    let new_zip = watch_a.join("NewPack.zip");
    {
        let f = File::create(&new_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("brand_new_from_zip.mp3", opts).unwrap();
        zw.write_all(&fs::read(&new_zip_track).unwrap()).unwrap();
        zw.finish().unwrap();
    }

    let s3 = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(s3.sorted_count, 2);
    assert_eq!(s3.dupe_count, 0);
    assert_eq!(s3.zips_extracted, 1);
    assert_eq!(s3.skipped_already_scanned, 2);
    assert!(output_dir.join("MUSIC").join("Trance").join("brand_new.wav").exists());
    assert!(output_dir
        .join("MUSIC")
        .join("Dubstep")
        .join("brand_new_from_zip.mp3")
        .exists());

    // Independent per-source-folder tracking: switch to WatchB, scan, then switch back to WatchA
    let b_track = watch_b.join("folder_b_track.mp3");
    write_synthetic_mp3(&b_track, Some("Drum & Bass"), Some("D"), Some("Four"), 0x50);
    config.watch_dir = Some(watch_b.clone());
    let sb = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(sb.sorted_count, 1);
    assert_eq!(sb.dupe_count, 0);
    assert_eq!(db.count_scanned_for_root(&watch_b).unwrap(), 1);
    assert_eq!(db.count_scanned_for_root(&watch_a).unwrap(), 4);

    // Switch back to WatchA: still skips all 4 previously scanned items
    config.watch_dir = Some(watch_a.clone());
    let sa_again =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(sa_again.sorted_count, 0);
    assert_eq!(sa_again.dupe_count, 0);
    assert_eq!(sa_again.skipped_already_scanned, 3); // loose_a + zip_a + new_zip remain in watch_a

    // Clearing scan history for WatchA resets only WatchA
    let cleared = db.clear_scanned_history_for_root(&watch_a).unwrap();
    assert!(cleared >= 3);
    assert_eq!(db.count_scanned_for_root(&watch_b).unwrap(), 1);
}

#[test]
fn pending_zips_backfill_skips_legacy_zip_case_insensitively() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("LegacyWatch");
    let output_dir = tmp.path().join("LegacyOut");
    fs::create_dir_all(&watch_dir).unwrap();

    let stage = tmp.path().join("stage");
    fs::create_dir_all(&stage).unwrap();
    let z_track = stage.join("legacy.mp3");
    write_synthetic_mp3(&z_track, Some("House"), Some("L"), Some("Legacy"), 0x61);

    let zip_path = watch_dir.join("LegacyPack.zip");
    {
        let f = File::create(&zip_path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("legacy.mp3", opts).unwrap();
        zw.write_all(&fs::read(&z_track).unwrap()).unwrap();
        zw.finish().unwrap();
    }

    let meta = fs::metadata(&zip_path).unwrap();
    let mtime = meta
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    let db = CatalogDb::open_in_memory().unwrap();
    // Simulate a legacy pending_zips row recorded with different casing on Windows
    let upper_zip_str = zip_path.to_string_lossy().to_uppercase();
    db.upsert_pending_zip(
        Path::new(&upper_zip_str),
        meta.len(),
        mtime,
        1,
        1,
        &[],
        &["House".to_string()],
    )
    .unwrap();

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let summary =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(summary.zips_extracted, 0);
    assert_eq!(summary.dupe_count, 0);
    assert_eq!(summary.skipped_already_scanned, 1);
}

#[test]
fn delete_tracks_removes_multiple_selected_tracks_across_filters_and_audio_config_defaults() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    let t1 = watch_dir.join("sorted_track.mp3");
    write_synthetic_mp3(&t1, Some("Techno"), Some("A"), Some("Sorted"), 0x11);
    let t2 = watch_dir.join("sorted_track_dupe.mp3");
    fs::copy(&t1, &t2).unwrap();
    let t3 = watch_dir.join("untagged_mystery.mp3");
    write_synthetic_mp3(&t3, None, None, None, 0x22);

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    assert_eq!(config.audio_output_device, None);
    assert!((config.audio_volume - 0.85).abs() < f32::EPSILON);

    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let s = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(s.sorted_count, 1);
    assert_eq!(s.dupe_count, 1);
    assert_eq!(s.unknown_count, 1);

    let dupes = db.list_tracks(TrackFilter::Dupe, "", None, 50).unwrap();
    let unknowns = db.list_tracks(TrackFilter::Unknown, "", None, 50).unwrap();
    assert_eq!(dupes.len(), 1);
    assert_eq!(unknowns.len(), 1);

    let ids_to_delete = vec![dupes[0].id, unknowns[0].id];
    let results = delete_tracks(&db, &ids_to_delete, true);
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|r| r.success));

    assert!(!Path::new(&dupes[0].file_path).exists());
    assert!(!Path::new(&unknowns[0].file_path).exists());
    assert!(db.list_tracks(TrackFilter::Dupe, "", None, 50).unwrap().is_empty());
    assert!(db.list_tracks(TrackFilter::Unknown, "", None, 50).unwrap().is_empty());
    assert_eq!(
        db.list_tracks(TrackFilter::Sorted, "", None, 50).unwrap().len(),
        1
    );
}

#[test]
fn sample_pack_and_app_zips_extract_to_dedicated_folders_without_polluting_music_library() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    let stage = tmp.path().join("Stage");
    fs::create_dir_all(&watch_dir).unwrap();
    fs::create_dir_all(&stage).unwrap();

    // 1. Sample pack ZIP with 8 short sequential WAVs + artwork + MIDI wrapped in a single folder
    let sample_wav_path = stage.join("sample.wav");
    write_synthetic_wav(&sample_wav_path, Some("House"), 0x12);
    let sample_wav_bytes = fs::read(&sample_wav_path).unwrap();

    let sp_zip = watch_dir.join("Hyper Micro House Grooves.zip");
    {
        let f = File::create(&sp_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        for i in 1..=4 {
            zw.start_file(format!("HyperPack/Percs/perc_0{i}.wav"), opts)
                .unwrap();
            zw.write_all(&sample_wav_bytes).unwrap();
            zw.start_file(format!("HyperPack/Kicks/kick_0{i}.wav"), opts)
                .unwrap();
            zw.write_all(&sample_wav_bytes).unwrap();
        }
        zw.start_file("HyperPack/Info/artwork.jpg", opts).unwrap();
        zw.write_all(b"jpegbytes").unwrap();
        zw.start_file("HyperPack/Midi/groove.mid", opts).unwrap();
        zw.write_all(b"midibytes").unwrap();
        zw.finish().unwrap();
    }

    // 2. App ZIP containing an installer .exe, a .vst3 plugin, and a demo.wav
    let app_zip = watch_dir.join("MySynth_v2_Installer.zip");
    {
        let f = File::create(&app_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("MySynth_Setup.exe", opts).unwrap();
        zw.write_all(b"MZ_FAKE_EXE_DATA").unwrap();
        zw.start_file("plugins/MySynth.vst3", opts).unwrap();
        zw.write_all(b"FAKE_VST3").unwrap();
        zw.start_file("demo.wav", opts).unwrap();
        zw.write_all(&sample_wav_bytes).unwrap();
        zw.finish().unwrap();
    }

    // 3. Regular music album ZIP with 4 non-sequential tracks -> must sort by genre normally
    let track_mp3 = stage.join("track.mp3");
    write_synthetic_mp3(&track_mp3, Some("Techno"), Some("DJ"), Some("Track"), 0x45);
    let track_bytes = fs::read(&track_mp3).unwrap();
    let album_zip = watch_dir.join("Techno_EP.zip");
    {
        let f = File::create(&album_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        for name in [
            "01 - Dawn Arrival.mp3",
            "02 - Neon Tunnel.mp3",
            "03 - Warehouse Pulse.mp3",
            "04 - Sunrise Dub.mp3",
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(&track_bytes).unwrap();
        }
        zw.finish().unwrap();
    }

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let s1 = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(s1.sample_packs_extracted, 1);
    assert_eq!(s1.apps_extracted, 1);
    assert_eq!(s1.zips_extracted, 3);
    // Only the 4 tracks from Techno_EP.zip (1 unique + 3 identical-byte dupes) enter music library;
    // sample pack WAVs and app demo.wav must NOT be sorted into House or tracked in `tracks`.
    assert_eq!(s1.sorted_count, 1);
    assert_eq!(s1.dupe_count, 3);
    assert!(!output_dir.join("House").exists());

    // Sample pack extracted cleanly (single wrapper folder unwrapped) into SAMPLEPACKS\<ZipStem>
    let sp_dest = output_dir
        .join("SAMPLEPACKS")
        .join("Hyper Micro House Grooves");
    assert!(sp_dest.join("Percs").join("perc_01.wav").exists());
    assert!(sp_dest.join("Kicks").join("kick_04.wav").exists());
    assert!(sp_dest.join("Info").join("artwork.jpg").exists());
    assert!(sp_dest.join("Midi").join("groove.mid").exists());

    // App package extracted cleanly into APPS\<ZipStem>
    let app_dest = output_dir.join("APPS").join("MySynth_v2_Installer");
    assert!(app_dest.join("MySynth_Setup.exe").exists());
    assert!(app_dest.join("plugins").join("MySynth.vst3").exists());
    assert!(app_dest.join("demo.wav").exists());

    // All 3 ZIPs queued in pending_zips for user confirmation
    let pending = db.list_pending_zips().unwrap();
    assert_eq!(pending.len(), 3);
    assert!(pending
        .iter()
        .any(|z| z.extracted_destinations == vec!["SAMPLEPACKS\\Hyper Micro House Grooves"]));
    assert!(pending
        .iter()
        .any(|z| z.extracted_destinations == vec!["APPS\\MySynth_v2_Installer"]));

    // Subsequent scan must skip all 3 ZIPs and sync_existing_output_library must NOT index SAMPLEPACKS or APPS
    let s2 = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(s2.zips_extracted, 0);
    assert_eq!(s2.sample_packs_extracted, 0);
    assert_eq!(s2.apps_extracted, 0);
    assert_eq!(s2.skipped_already_scanned, 3);
    assert_eq!(
        db.list_tracks(TrackFilter::All, "", None, 100).unwrap().len(),
        4
    );
}

#[test]
fn audio_dsp_mel_spectrogram_generates_valid_96_band_patches() {
    let tmp = TempDir::new().unwrap();
    let wav_path = tmp.path().join("tone_44k.wav");

    // Generate 2.5 seconds of 440 Hz stereo PCM WAV at 44,100 Hz
    let sample_rate: u32 = 44_100;
    let channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let total_frames = (sample_rate as f32 * 2.5) as usize;
    let mut pcm_bytes = Vec::with_capacity(total_frames * 4);
    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let sample = ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 12000.0) as i16;
        pcm_bytes.extend_from_slice(&sample.to_le_bytes());
        pcm_bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let byte_rate = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
    let block_align = channels * (bits_per_sample / 8);

    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    let riff_size = 4 + (8 + 16) + (8 + pcm_bytes.len() as u32);
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm_bytes.len() as u32).to_le_bytes());
    wav.extend_from_slice(&pcm_bytes);
    fs::write(&wav_path, &wav).unwrap();

    let (mono_16k, dur) = decode_audio_to_mono_16khz(&wav_path).unwrap();
    assert!((dur - 2.5).abs() < 0.05);
    assert!(mono_16k.len() > 38_000 && mono_16k.len() < 42_000);

    let patches = extract_effnet_mel_patches(&mono_16k, 20);
    assert!(!patches.is_empty());
    for patch in &patches {
        assert_eq!(patch.len(), PATCH_FRAMES * NUM_MEL_BANDS);
        assert!(patch.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(patch.iter().any(|v| *v > 0.01));
    }
}

#[test]
fn discogs_label_mapping_normalizes_subgenres_and_aliases() {
    let engine = GenreEngine::new(&default_genre_aliases());
    assert_eq!(
        map_discogs_label("Electronic---Drum n Bass", &engine).as_deref(),
        Some("Drum & Bass")
    );
    assert_eq!(
        map_discogs_label("Electronic---Tech House", &engine).as_deref(),
        Some("Tech House")
    );
    assert_eq!(
        map_discogs_label("Electronic---Psy-Trance", &engine).as_deref(),
        Some("Psytrance")
    );
    assert_eq!(
        map_discogs_label("Hip Hop---Boom Bap", &engine).as_deref(),
        Some("Boom Bap")
    );
    assert_eq!(map_discogs_label("Non-Music---Spoken Word", &engine), None);
}

struct MockAnalyzer;

impl GenreAnalyzer for MockAnalyzer {
    fn model_name(&self) -> &str {
        "MockEffNet"
    }

    fn analyze_audio(&self, audio_path: &Path) -> anyhow::Result<Vec<GenrePrediction>> {
        let name = audio_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.contains("wrong_mp3") {
            Ok(vec![
                GenrePrediction {
                    genre: "Drum & Bass".to_string(),
                    confidence: 0.88,
                },
                GenrePrediction {
                    genre: "Jungle".to_string(),
                    confidence: 0.42,
                },
            ])
        } else if name.contains("wrong_wav") {
            Ok(vec![GenrePrediction {
                genre: "House".to_string(),
                confidence: 0.74,
            }])
        } else if name.contains("keep_me") {
            Ok(vec![GenrePrediction {
                genre: "Ambient".to_string(),
                confidence: 0.65,
            }])
        } else {
            Ok(vec![GenrePrediction {
                genre: "Techno".to_string(),
                confidence: 0.91,
            }])
        }
    }
}

#[test]
fn regene_analysis_review_retag_and_relocate_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    // 1. MP3 tagged as "Pop" (preserving Artist & Title) -> MockAnalyzer predicts "Drum & Bass"
    let mp3_wrong = watch_dir.join("wrong_mp3.mp3");
    write_synthetic_mp3(
        &mp3_wrong,
        Some("Pop"),
        Some("Sub Focus"),
        Some("Solar"),
        0x11,
    );

    // 2. WAV tagged as "Jazz" -> MockAnalyzer predicts "House", user overrides to "Melodic Techno"
    let wav_wrong = watch_dir.join("wrong_wav.wav");
    write_synthetic_wav(&wav_wrong, Some("Jazz"), 0x22);

    // 3. MP3 tagged as "Trance" -> MockAnalyzer predicts "Ambient", user keeps original
    let mp3_keep = watch_dir.join("keep_me.mp3");
    write_synthetic_mp3(&mp3_keep, Some("Trance"), Some("Artist K"), Some("Stay"), 0x33);

    // 4. MP3 already correctly tagged as "Techno" -> Matched automatically
    let mp3_ok = watch_dir.join("already_good.mp3");
    write_synthetic_mp3(&mp3_ok, Some("Techno"), Some("Richie"), Some("Good"), 0x44);

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let genre_engine = GenreEngine::new(&config.genre_aliases);
    let summary = run_regene_analysis(
        &MockAnalyzer,
        &db,
        &genre_engine,
        ReGenreScope::AllLibrary,
        0.30,
        false,
        &cancel,
        |_| {},
    )
    .unwrap();

    assert_eq!(summary.analyzed_count, 4);
    assert_eq!(summary.matched_count, 1);
    assert_eq!(summary.flagged_count, 3);

    let pending = db.list_regene_proposals(Some("Pending")).unwrap();
    assert_eq!(pending.len(), 3);

    let p_mp3 = pending
        .iter()
        .find(|p| p.file_name == "wrong_mp3.mp3")
        .unwrap();
    let p_wav = pending
        .iter()
        .find(|p| p.file_name == "wrong_wav.wav")
        .unwrap();
    let p_keep = pending
        .iter()
        .find(|p| p.file_name == "keep_me.mp3")
        .unwrap();

    db.set_regene_decision(p_mp3.id, &ReGenreDecision::Approved)
        .unwrap();
    db.set_regene_decision(
        p_wav.id,
        &ReGenreDecision::Overridden("Melodic Techno".to_string()),
    )
    .unwrap();
    db.set_regene_decision(p_keep.id, &ReGenreDecision::KeptOriginal)
        .unwrap();

    let results = apply_approved_regene_proposals(&db, &output_dir).unwrap();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|r| r.success));

    // Verify files moved to new folders and kept track stays in Trance
    let new_mp3_path = output_dir
        .join("MUSIC")
        .join("Drum & Bass")
        .join("wrong_mp3.mp3");
    let new_wav_path = output_dir
        .join("MUSIC")
        .join("Melodic Techno")
        .join("wrong_wav.wav");
    let kept_mp3_path = output_dir.join("MUSIC").join("Trance").join("keep_me.mp3");
    assert!(new_mp3_path.exists());
    assert!(new_wav_path.exists());
    assert!(kept_mp3_path.exists());
    assert!(!output_dir
        .join("MUSIC")
        .join("Pop")
        .join("wrong_mp3.mp3")
        .exists());
    assert!(!output_dir
        .join("MUSIC")
        .join("Jazz")
        .join("wrong_wav.wav")
        .exists());

    // Verify embedded ID3v2 and RIFF INFO genre tags were actually rewritten on disk, preserving Artist & Title
    let mp3_probe = Probe::open(&new_mp3_path).unwrap().read().unwrap();
    let mp3_tag = mp3_probe.primary_tag().unwrap();
    assert_eq!(mp3_tag.genre().as_deref(), Some("Drum & Bass"));
    assert_eq!(mp3_tag.artist().as_deref(), Some("Sub Focus"));
    assert_eq!(mp3_tag.title().as_deref(), Some("Solar"));

    let wav_probe = Probe::open(&new_wav_path).unwrap().read().unwrap();
    let wav_tag = wav_probe
        .tag(TagType::RiffInfo)
        .or_else(|| wav_probe.primary_tag())
        .unwrap();
    assert_eq!(wav_tag.genre().as_deref(), Some("Melodic Techno"));

    // Verify SQLite track records & regene_counts updated
    let updated_mp3 = db.get_track_by_id(p_mp3.track_id).unwrap().unwrap();
    assert_eq!(updated_mp3.genre, "Drum & Bass");
    assert_eq!(updated_mp3.genre_source, "Re-genre AI");

    let counts = db.regene_counts().unwrap();
    assert_eq!(counts.pending, 0);
    assert_eq!(counts.approved, 0);
    assert_eq!(counts.applied, 2);
    assert_eq!(counts.kept, 1);
    assert_eq!(counts.matched, 1);
}

#[test]
#[ignore = "Requires internet on first run to download ~18 MB Discogs-EffNet ONNX model"]
fn live_discogs_effnet_onnx_load_and_infer_smoke() {
    let cancel = AtomicBool::new(false);
    if !is_model_installed() {
        download_effnet_model(&cancel, |_, _, _| {}).unwrap();
    }
    assert!(is_model_installed());

    let engine = GenreEngine::new(&default_genre_aliases());
    let analyzer = DiscogsEffNetAnalyzer::load_default(engine).unwrap();

    let tmp = TempDir::new().unwrap();
    let wav_path = tmp.path().join("synth_loop.wav");
    let sample_rate: u32 = 44_100;
    let total_frames = sample_rate as usize * 3;
    let mut pcm_bytes = Vec::with_capacity(total_frames * 4);
    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let s = ((2.0 * std::f32::consts::PI * 110.0 * t).sin() * 14000.0) as i16;
        pcm_bytes.extend_from_slice(&s.to_le_bytes());
        pcm_bytes.extend_from_slice(&s.to_le_bytes());
    }
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    let riff_size = 4 + (8 + 16) + (8 + pcm_bytes.len() as u32);
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm_bytes.len() as u32).to_le_bytes());
    wav.extend_from_slice(&pcm_bytes);
    fs::write(&wav_path, &wav).unwrap();

    let preds = analyzer.analyze_audio(&wav_path).unwrap();
    println!("Live Discogs-EffNet predictions: {preds:?}");
    assert!(!preds.is_empty());
    assert!(preds
        .iter()
        .all(|p| p.confidence.is_finite() && p.confidence > 0.0 && p.confidence <= 1.0));
}

#[test]
fn reassign_tracks_genre_moves_multiple_selected_tracks_and_keeps_already_placed_file() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    let t1 = watch_dir.join("unknown_one.mp3");
    write_synthetic_mp3(&t1, None, None, None, 0x11);
    let t2 = watch_dir.join("wrong_pop.mp3");
    write_synthetic_mp3(&t2, Some("Pop"), Some("Art"), Some("Two"), 0x22);
    let t3 = watch_dir.join("already_techno.mp3");
    write_synthetic_mp3(&t3, Some("Techno"), Some("Art"), Some("Three"), 0x33);

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let all = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(all.len(), 3);
    let ids: Vec<i64> = all.iter().map(|t| t.id).collect();

    let results = reassign_tracks_genre(&db, &output_dir, &ids, "Techno");
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r.success));

    // All 3 tracks live under Techno without unnecessary (2) rename for already_techno.mp3
    assert!(output_dir
        .join("MUSIC")
        .join("Techno")
        .join("unknown_one.mp3")
        .exists());
    assert!(output_dir
        .join("MUSIC")
        .join("Techno")
        .join("wrong_pop.mp3")
        .exists());
    assert!(output_dir
        .join("MUSIC")
        .join("Techno")
        .join("already_techno.mp3")
        .exists());
    assert!(!output_dir
        .join("MUSIC")
        .join("Techno")
        .join("already_techno (2).mp3")
        .exists());
    assert!(!output_dir.join("UNKNOWN").join("unknown_one.mp3").exists());
    assert!(!output_dir
        .join("MUSIC")
        .join("Pop")
        .join("wrong_pop.mp3")
        .exists());

    let sorted = db.list_tracks(TrackFilter::Sorted, "", None, 50).unwrap();
    assert_eq!(sorted.len(), 3);
    assert!(sorted.iter().all(|t| t.genre == "Techno"));
}

#[test]
fn rescan_library_database_prunes_externally_deleted_files_and_syncs_new_ones() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    let stage = tmp.path().join("Stage");
    fs::create_dir_all(&watch_dir).unwrap();
    fs::create_dir_all(&stage).unwrap();

    // 2 loose tracks + 1 music ZIP so we get 3 sorted tracks and 1 pending ZIP
    let t1 = watch_dir.join("house_one.mp3");
    write_synthetic_mp3(&t1, Some("House"), Some("Art1"), Some("One"), 0x11);
    let t2 = watch_dir.join("techno_two.mp3");
    write_synthetic_mp3(&t2, Some("Techno"), Some("Art2"), Some("Two"), 0x22);

    let zip_track = stage.join("trance_zipped.mp3");
    write_synthetic_mp3(&zip_track, Some("Trance"), Some("Art3"), Some("Three"), 0x33);
    let zip_path = watch_dir.join("TrancePack.zip");
    {
        let f = File::create(&zip_path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("trance_zipped.mp3", opts).unwrap();
        zw.write_all(&fs::read(&zip_track).unwrap()).unwrap();
        zw.finish().unwrap();
    }

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let pass = run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(pass.sorted_count, 3);
    assert_eq!(pass.zips_extracted, 1);

    let all_before = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(all_before.len(), 3);
    assert_eq!(db.list_pending_zips().unwrap().len(), 1);

    // Attach a Re-genre proposal to house_one.mp3 to confirm foreign-key cascade cleanup
    let house_row = all_before
        .iter()
        .find(|t| t.file_name == "house_one.mp3")
        .unwrap();
    db.upsert_regene_proposal(&ReGenreProposal {
        track_id: house_row.id,
        current_genre: "House".to_string(),
        proposed_genre: "Tech House".to_string(),
        confidence: 0.92,
        runner_ups: vec![GenrePrediction {
            genre: "Tech House".to_string(),
            confidence: 0.92,
        }],
        analyzer_model: "test-model".to_string(),
        decision: ReGenreDecision::Pending,
    })
    .unwrap();
    assert_eq!(db.list_regene_proposals(None).unwrap().len(), 1);

    // Simulate user deleting house_one.mp3 and TrancePack.zip outside the app,
    // and manually placing a new MP3 directly into <output_dir>/MUSIC/Techno/
    fs::remove_file(&house_row.file_path).unwrap();
    fs::remove_file(&zip_path).unwrap();
    let external_track = output_dir
        .join("MUSIC")
        .join("Techno")
        .join("external_added.mp3");
    write_synthetic_mp3(&external_track, Some("Techno"), Some("Ext"), Some("Added"), 0x44);

    let genre_engine = GenreEngine::new(&default_genre_aliases());
    let summary = rescan_library_database(&db, Some(&output_dir), &genre_engine, true).unwrap();
    assert_eq!(summary.checked_tracks, 3);
    assert_eq!(summary.removed_tracks, 1);
    assert_eq!(summary.removed_pending_zips, 1);
    assert_eq!(summary.added_tracks, 1);

    let all_after = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(all_after.len(), 3);
    assert!(!all_after.iter().any(|t| t.file_name == "house_one.mp3"));
    assert!(all_after.iter().any(|t| t.file_name == "external_added.mp3"));
    assert!(db.list_regene_proposals(None).unwrap().is_empty());
    assert!(db.list_pending_zips().unwrap().is_empty());

    // Unmounted / non-existent output folder safety guard must fail cleanly without pruning tracks
    let missing_out = tmp.path().join("UnmountedDrive");
    assert!(rescan_library_database(&db, Some(&missing_out), &genre_engine, true).is_err());
    assert_eq!(db.list_tracks(TrackFilter::All, "", None, 50).unwrap().len(), 3);
}

#[test]
fn hide_loops_setting_filters_loops_folder_tracks_without_deleting_them() {
    assert!(!AppConfig::default().hide_loops_in_library);

    let tmp = TempDir::new().unwrap();
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(output_dir.join("LOOPS").join("Drums")).unwrap();
    fs::create_dir_all(output_dir.join("House")).unwrap();
    fs::create_dir_all(output_dir.join("Techno")).unwrap();

    write_synthetic_wav(&output_dir.join("LOOPS").join("beat_01.wav"), Some("LOOPS"), 0x11);
    write_synthetic_wav(
        &output_dir.join("LOOPS").join("Drums").join("kick_01.wav"),
        None,
        0x22,
    );
    // File with "loops" in filename inside House folder must remain visible
    write_synthetic_mp3(
        &output_dir.join("House").join("my_loops_track.mp3"),
        Some("House"),
        Some("Art"),
        Some("My Loops Track"),
        0x33,
    );
    write_synthetic_mp3(
        &output_dir.join("Techno").join("club.mp3"),
        Some("Techno"),
        Some("Art"),
        Some("Club"),
        0x44,
    );

    let db = CatalogDb::open_in_memory().unwrap();
    let genre_engine = GenreEngine::new(&default_genre_aliases());
    let summary = rescan_library_database(&db, Some(&output_dir), &genre_engine, true).unwrap();
    assert_eq!(summary.added_tracks, 4);

    // When hide_loops = false, all 4 tracks and LOOPS genre are visible
    let all_visible = db
        .list_tracks_filtered(TrackFilter::All, "", None, false, 50)
        .unwrap();
    assert_eq!(all_visible.len(), 4);
    let genres_visible = db.genre_counts_filtered(false).unwrap();
    assert!(genres_visible.iter().any(|g| g.genre == "LOOPS"));
    assert_eq!(db.dashboard_stats_filtered(false).unwrap().sorted_tracks, 4);

    // When hide_loops = true, LOOPS folder files (including nested subfolders) are hidden
    let filtered = db
        .list_tracks_filtered(TrackFilter::All, "", None, true, 50)
        .unwrap();
    assert_eq!(filtered.len(), 2);
    assert!(filtered.iter().any(|t| t.file_name == "my_loops_track.mp3"));
    assert!(filtered.iter().any(|t| t.file_name == "club.mp3"));
    assert!(!filtered.iter().any(|t| t.file_name == "beat_01.wav"));
    assert!(!filtered.iter().any(|t| t.file_name == "kick_01.wav"));

    let genres_filtered = db.genre_counts_filtered(true).unwrap();
    assert!(!genres_filtered.iter().any(|g| g.genre == "LOOPS"));
    let stats_filtered = db.dashboard_stats_filtered(true).unwrap();
    assert_eq!(stats_filtered.sorted_tracks, 2);
    assert_eq!(stats_filtered.distinct_genres, 2);

    // Nothing was removed from the database when toggling back
    assert_eq!(
        db.list_tracks_filtered(TrackFilter::All, "", None, false, 50)
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn sinc_resampler_and_fakeprint_extractor_produce_3585_normalized_features() {
    // Generate 1.5s of 44.1 kHz audio with harmonic peaks inside 1–8 kHz
    let sr = 44_100u32;
    let total = (sr as f32 * 1.5) as usize;
    let samples: Vec<f32> = (0..total)
        .map(|i| {
            let t = i as f32 / sr as f32;
            0.35 * (2.0 * std::f32::consts::PI * 2200.0 * t).sin()
                + 0.25 * (2.0 * std::f32::consts::PI * 5100.0 * t).sin()
        })
        .collect();

    let resampled = sinc_resample_hann(&samples, sr, 16_000);
    let expected_len = (total * 16_000) / sr as usize;
    assert!((resampled.len() as isize - expected_len as isize).abs() <= 4);

    let fp = extract_fakeprint_features(&resampled).unwrap();
    assert_eq!(fp.features.len(), FAKEPRINT_FEATURES);
    assert!(fp
        .features
        .iter()
        .all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
    assert!(fp.features.iter().copied().fold(0.0f32, f32::max) > 0.9);
    assert!(
        fp.peak_freqs_hz
            .iter()
            .any(|&hz| (hz - 2200.0).abs() < 40.0),
        "Expected peak near 2200 Hz, got {:?}",
        fp.peak_freqs_hz
    );
}

#[test]
fn ai_tag_hint_matches_suno_udio_without_false_positive_on_studio() {
    assert_eq!(
        inspect_ai_tag_hint_from_text(&["Created with Suno AI v4"]),
        Some("Suno".to_string())
    );
    assert_eq!(
        inspect_ai_tag_hint_from_text(&["Encoded by Udio"]),
        Some("Udio".to_string())
    );
    assert_eq!(
        inspect_ai_tag_hint_from_text(&["Studio Recording - Berlin Studio"]),
        None
    );
    assert_eq!(
        inspect_ai_tag_hint_from_text(&["Audio Mastering Suite"]),
        None
    );
}

struct MockAiAnalyzer;

impl AiAudioAnalyzer for MockAiAnalyzer {
    fn model_name(&self) -> &str {
        "mock-fakeprint"
    }

    fn analyze_audio(&self, audio_path: &Path) -> anyhow::Result<AiTrackAnalysis> {
        let name = audio_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let (prob, hint) = if name.contains("suno") {
            (0.94, Some("Suno".to_string()))
        } else {
            (0.08, None)
        };
        Ok(AiTrackAnalysis {
            ai_probability: prob,
            peak_freqs_hz: if prob > 0.5 { vec![3100.0] } else { Vec::new() },
            max_residue_db: if prob > 0.5 { 4.2 } else { 0.7 },
            duration_secs: 120.0,
            tag_hint: hint,
            evidence: format!("Score {:.1}%", prob * 100.0),
        })
    }
}

#[test]
fn ai_detection_scan_db_persistence_cascade_and_move_to_ai_folder() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    let ai_track = watch_dir.join("suno_house_banger.mp3");
    write_synthetic_mp3(&ai_track, Some("House"), Some("SynthAI"), Some("Banger"), 0x11);
    let human_track = watch_dir.join("real_techno.mp3");
    write_synthetic_mp3(&human_track, Some("Techno"), Some("HumanDJ"), Some("Club"), 0x22);

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let scan = run_ai_detection_scan(
        &db,
        &MockAiAnalyzer,
        &ReGenreScope::AllLibrary,
        false,
        false,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(scan.analyzed_count, 2);
    assert_eq!(scan.likely_ai_count, 1);
    assert_eq!(scan.likely_human_count, 1);

    let counts = db.ai_detection_counts().unwrap();
    assert_eq!(counts.total, 2);
    assert_eq!(counts.likely_ai, 1);
    assert_eq!(counts.likely_human, 1);

    let ai_rows = db.list_ai_detections(Some("LikelyAi"), "").unwrap();
    assert_eq!(ai_rows.len(), 1);
    assert_eq!(ai_rows[0].verdict, AiVerdict::LikelyAi);
    let ai_track_id = ai_rows[0].track_id;

    // Move flagged track to <Output>/AI_GENERATED
    let move_res = move_tracks_to_ai_folder(&db, &output_dir, &[ai_track_id]);
    assert_eq!(move_res.len(), 1);
    assert!(move_res[0].success);
    assert!(output_dir
        .join("AI_GENERATED")
        .join("suno_house_banger.mp3")
        .exists());
    assert!(!output_dir
        .join("MUSIC")
        .join("House")
        .join("suno_house_banger.mp3")
        .exists());

    // Delete human track and confirm cascading delete removes its ai_detections row
    let human_rows = db.list_ai_detections(Some("LikelyHuman"), "").unwrap();
    assert_eq!(human_rows.len(), 1);
    let del_res = delete_tracks(&db, &[human_rows[0].track_id], true);
    assert!(del_res[0].success);
    assert_eq!(db.ai_detection_counts().unwrap().total, 1);
}

#[test]
#[ignore = "Requires internet on first run to download ~15 KB lofcz/ai-music-detector ONNX model"]
fn live_ai_detector_onnx_download_and_infer_smoke() {
    let cancel = AtomicBool::new(false);
    if !is_ai_detector_model_installed() {
        download_ai_detector_model(&cancel, |_, _, _| {}).unwrap();
    }
    assert!(is_ai_detector_model_installed());

    let analyzer = FakeprintOnnxAnalyzer::load_default().unwrap();

    // Synthesize a 12s 44.1 kHz WAV clip and verify ONNX inference returns a clean bounded probability
    let tmp = TempDir::new().unwrap();
    let wav_path = tmp.path().join("smoke_ai_test.wav");
    let sample_rate = 44_100u32;
    let total_frames = sample_rate as usize * 12;
    let mut pcm_bytes = Vec::with_capacity(total_frames * 4);
    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let sample = (0.3 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            + 0.2 * (2.0 * std::f32::consts::PI * 2200.0 * t).sin())
            .clamp(-1.0, 1.0);
        let s16 = (sample * 32767.0) as i16;
        pcm_bytes.extend_from_slice(&s16.to_le_bytes());
        pcm_bytes.extend_from_slice(&s16.to_le_bytes());
    }
    let data_len = pcm_bytes.len() as u32;
    let riff_size = 36 + data_len;
    let mut wav = Vec::with_capacity(44 + pcm_bytes.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm_bytes);
    fs::write(&wav_path, &wav).unwrap();

    let analysis = analyzer.analyze_audio(&wav_path).unwrap();
    println!("Live AI Detector ONNX analysis: {analysis:?}");
    assert!(analysis.ai_probability.is_finite());
    assert!((0.0..=1.0).contains(&analysis.ai_probability));
}

#[test]
fn default_config_starts_safe_with_auto_scan_off_and_disclaimer_unaccepted() {
    let cfg = AppConfig::default();
    assert!(!cfg.auto_scan_enabled);
    assert!(!cfg.instant_watch_enabled);
    assert!(!cfg.copy_instead_of_move);
    assert_eq!(cfg.disclaimer_accepted_version, 0);
    const {
        assert!(CURRENT_DISCLAIMER_VERSION >= 1);
    }
    assert!(cfg.acknowledged_watch_dirs.is_empty());
}

#[test]
fn watch_folder_safety_detects_serato_traktor_markers_tags_and_genre_subfolders() {
    let tmp = TempDir::new().unwrap();

    // 1. Clean fresh Downloads staging folder should be Safe
    let clean_downloads = tmp.path().join("IncomingDrops");
    fs::create_dir_all(&clean_downloads).unwrap();
    write_synthetic_mp3(
        &clean_downloads.join("new_promo.mp3"),
        Some("House"),
        Some("Artist"),
        Some("Promo"),
        0x11,
    );
    let clean_report = inspect_watch_folder_safety(&clean_downloads, None);
    assert_eq!(clean_report.risk_level, RiskLevel::Safe);
    assert!(!clean_report.is_risky());

    // 2. Folder containing _Serato_ marker + already-sorted genre subfolders -> High risk
    let dj_lib = tmp.path().join("MyDJCrates");
    fs::create_dir_all(dj_lib.join("_Serato_")).unwrap();
    for g in ["House", "Techno", "Minimal", "Drum & Bass"] {
        fs::create_dir_all(dj_lib.join(g)).unwrap();
    }
    let dj_report = inspect_watch_folder_safety(&dj_lib, None);
    assert_eq!(dj_report.risk_level, RiskLevel::High);
    assert!(dj_report.genre_subfolder_count >= 4);
    assert!(dj_report.findings.iter().any(|f| f.category.contains("Serato")));
    assert!(dj_report
        .findings
        .iter()
        .any(|f| f.category.contains("Genre Folders")));

    // 3. Embedded Serato/Traktor binary chunk marker inside an audio file -> High risk
    let tagged_dir = tmp.path().join("TaggedCrates");
    fs::create_dir_all(&tagged_dir).unwrap();
    let serato_mp3 = tagged_dir.join("analyzed_track.mp3");
    write_synthetic_mp3(&serato_mp3, Some("Techno"), Some("DJ"), Some("Cue"), 0x22);
    let mut bytes = fs::read(&serato_mp3).unwrap();
    bytes.splice(0..0, b"Serato BeatGrid\0\0".iter().copied());
    fs::write(&serato_mp3, &bytes).unwrap();

    let tag_report = inspect_watch_folder_safety(&tagged_dir, None);
    assert_eq!(tag_report.risk_level, RiskLevel::High);
    assert_eq!(tag_report.serato_tagged_tracks, 1);

    // 4. Acknowledgment check matches canonical paths
    let mut cfg = AppConfig::default();
    assert!(!is_watch_dir_acknowledged(&cfg, &tagged_dir));
    cfg.acknowledged_watch_dirs
        .push(normalize_db_path(&tagged_dir));
    assert!(is_watch_dir_acknowledged(&cfg, &tagged_dir));
}

#[test]
fn copy_mode_copies_loose_tracks_without_deleting_originals_and_skips_on_rescan() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    let src1 = watch_dir.join("deep_groove.mp3");
    write_synthetic_mp3(&src1, Some("Deep House"), Some("DJ"), Some("Groove"), 0x51);
    let src2 = watch_dir.join("mystery_cut.mp3");
    write_synthetic_mp3(&src2, None, None, None, 0x52);

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        copy_instead_of_move: true,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let pass1 =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(pass1.sorted_count, 1);
    assert_eq!(pass1.unknown_count, 1);

    // Originals stay untouched in Watch Folder AND verified copies exist in Output Folder
    assert!(src1.is_file());
    assert!(src2.is_file());
    assert!(output_dir
        .join("MUSIC")
        .join("Deep House")
        .join("deep_groove.mp3")
        .is_file());
    assert!(output_dir
        .join("UNKNOWN")
        .join("mystery_cut.mp3")
        .is_file());

    // Subsequent scan must ignore already-copied originals in Watch Folder (zero dupes created)
    let pass2 =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(pass2.sorted_count, 0);
    assert_eq!(pass2.dupe_count, 0);
    assert_eq!(pass2.skipped_already_scanned, 2);
}

#[test]
fn pack_and_app_mode_ignores_loose_audio_and_routes_all_zips_to_packs_or_apps() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    // Helper MP3 & WAV payloads staged outside watch_dir so they aren't picked up as loose files
    let tmp_media = tmp.path().join("Staging");
    fs::create_dir_all(&tmp_media).unwrap();
    let sample_mp3 = tmp_media.join("LongStem.mp3");
    write_synthetic_mp3(&sample_mp3, Some("Tech House"), Some("Pack"), Some("Vocal"), 0x61);
    let sample_wav = tmp_media.join("LoopStem.wav");
    write_synthetic_wav(&sample_wav, Some("House"), 0x62);
    let mp3_bytes = fs::read(&sample_mp3).unwrap();
    let wav_bytes = fs::read(&sample_wav).unwrap();

    // 1. Loose MP3 in Watch Folder (should be completely ignored while pack_and_app_mode = true)
    let loose_mp3 = watch_dir.join("LooseTrack.mp3");
    write_synthetic_mp3(&loose_mp3, Some("Tech House"), Some("DJ"), Some("Drop"), 0x63);

    // 2. Preset/MIDI-only ZIP (0 audio files): first scanned in Music mode so it gets recorded as `skipped_empty`
    let preset_zip = watch_dir.join("Serum_Presets_Vol1.zip");
    {
        let file = File::create(&preset_zip).unwrap();
        let mut zw = ZipWriter::new(file);
        zw.start_file("Bass/Reese.vital", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"{preset:1}").unwrap();
        zw.start_file("Chords/Prog.mid", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"MThd\x00\x00\x00\x06").unwrap();
        zw.finish().unwrap();
    }

    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    // Run Music mode first before dropping loose MP3 so preset_zip gets recorded as `skipped_empty`
    let mut music_cfg = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        pack_and_app_mode: false,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    fs::remove_file(&loose_mp3).unwrap();
    let pre_pass =
        run_processing_pass(&music_cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(pre_pass.zips_extracted, 0);

    // Now place loose MP3, an audio-containing sample pack ZIP (which normal mode would treat as MusicTracks), and a VST ZIP
    write_synthetic_mp3(&loose_mp3, Some("Tech House"), Some("DJ"), Some("Drop"), 0x63);

    let stems_zip = watch_dir.join("Vocal_Loops_2026.zip");
    {
        let file = File::create(&stems_zip).unwrap();
        let mut zw = ZipWriter::new(file);
        zw.start_file("Vox_Full_126.mp3", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(&mp3_bytes).unwrap();
        zw.start_file("Synth_Lead.wav", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(&wav_bytes).unwrap();
        zw.finish().unwrap();
    }

    let vst_zip = watch_dir.join("MySynth_v2.zip");
    {
        let file = File::create(&vst_zip).unwrap();
        let mut zw = ZipWriter::new(file);
        zw.start_file("MySynth.vst3/Contents/x86_64-win/MySynth.vst3", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"VST3-BIN").unwrap();
        zw.start_file("README.txt", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"Install notes").unwrap();
        zw.finish().unwrap();
    }

    // Switch ON Packs & Apps mode
    music_cfg.pack_and_app_mode = true;
    let pack_pass =
        run_processing_pass(&music_cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert!(pack_pass.errors.is_empty(), "errors: {:?}", pack_pass.errors);
    assert_eq!(pack_pass.sorted_count, 0);
    assert_eq!(pack_pass.unknown_count, 0);
    assert_eq!(pack_pass.dupe_count, 0);
    assert_eq!(pack_pass.sample_packs_extracted, 2);
    assert_eq!(pack_pass.apps_extracted, 1);
    assert_eq!(pack_pass.zips_extracted, 3);

    // Loose MP3 stays untouched in Watch Folder and zero tracks enter music library
    assert!(loose_mp3.is_file());
    assert!(!output_dir.join("MUSIC").join("Tech House").exists());
    assert!(db
        .list_tracks(TrackFilter::All, "", None, 100)
        .unwrap()
        .is_empty());

    // Sample packs (both audio-containing pack AND previously skipped preset ZIP) extracted under SAMPLEPACKS\
    assert!(output_dir
        .join("SAMPLEPACKS")
        .join("Vocal_Loops_2026")
        .join("Vox_Full_126.mp3")
        .is_file());
    assert!(output_dir
        .join("SAMPLEPACKS")
        .join("Serum_Presets_Vol1")
        .join("Bass")
        .join("Reese.vital")
        .is_file());

    // App / VST archive extracted under APPS\
    assert!(output_dir
        .join("APPS")
        .join("MySynth_v2")
        .join("README.txt")
        .is_file());

    // All 3 ZIPs queued in ZIP Cleanup
    let pending = db.list_pending_zips().unwrap();
    assert_eq!(pending.len(), 3);
    assert!(pending
        .iter()
        .all(|p| p.status == ZipCleanupStatus::PendingConfirmation));

    // Switch back to Music mode: previously ignored loose MP3 is now sorted, and the 3 extracted ZIPs are skipped
    music_cfg.pack_and_app_mode = false;
    let music_pass =
        run_processing_pass(&music_cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(music_pass.sorted_count, 1);
    assert_eq!(music_pass.zips_extracted, 0);
    assert!(!loose_mp3.exists());
    assert!(output_dir
        .join("MUSIC")
        .join("Tech House")
        .join("LooseTrack.mp3")
        .is_file());
}

fn build_pcm_wav_bytes(sample_rate: u32, channels: u16, bits_per_sample: u16, duration_secs: u32) -> Vec<u8> {
    let bytes_per_sample = (bits_per_sample as u32) / 8;
    let byte_rate = sample_rate * (channels as u32) * bytes_per_sample;
    let block_align = channels * (bits_per_sample / 8);
    let data_bytes_len = byte_rate * duration_secs;

    let mut wav = Vec::with_capacity(44 + data_bytes_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + data_bytes_len).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes_len.to_le_bytes());
    wav.resize(44 + data_bytes_len as usize, 0x1Au8);
    wav
}

#[test]
fn smart_zip_classifier_handles_24bit_wav_loops_subfolders_tags_and_ambiguous_review() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    // 1. 24-bit 48 kHz 30s stereo WAV loops (~8.64 MB each, > 8 MB old threshold!) -> MUST be SamplePack
    let wav_24bit_30s = build_pcm_wav_bytes(48_000, 2, 24, 30);
    assert!(wav_24bit_30s.len() > 8_000_000);
    let loops_zip = watch_dir.join("Heavy_24bit_Loops.zip");
    {
        let f = File::create(&loops_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for name in ["Alpha_Loop.wav", "Beta_Loop.wav", "Gamma_Loop.wav", "Delta_Loop.wav"] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(&wav_24bit_30s).unwrap();
        }
        zw.finish().unwrap();
    }

    // 2. Borderline 4 untagged 90s WAVs with neutral names -> MUST queue for ambiguous review under AskBeforeExtracting
    let wav_16bit_90s = build_pcm_wav_bytes(22_050, 1, 16, 90);
    let mystery_zip = watch_dir.join("Mystery_Four.zip");
    {
        let f = File::create(&mystery_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for name in ["Alpha.wav", "Beta.wav", "Gamma.wav", "Delta.wav"] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(&wav_16bit_90s).unwrap();
        }
        zw.finish().unwrap();
    }

    // 3. Tagged Beatport/promo MP3 ZIP (distinct audio payloads) -> MUST sort cleanly into MusicTracks genre folders
    let stage = tmp.path().join("Stage");
    fs::create_dir_all(&stage).unwrap();
    let promo_zip = watch_dir.join("Friday_Promo_Pack.zip");
    {
        let f = File::create(&promo_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        for (idx, (name, title, seed)) in [
            ("DJ Nova - Warehouse (Extended Mix).mp3", "Warehouse (Extended Mix)", 0x71u8),
            ("Elena - Night Drive (Original Mix).mp3", "Night Drive (Original Mix)", 0x72u8),
            ("Kora - Signal (Club Mix).mp3", "Signal (Club Mix)", 0x73u8),
        ]
        .into_iter()
        .enumerate()
        {
            let p = stage.join(format!("promo_{idx}.mp3"));
            write_synthetic_mp3(&p, Some("Tech House"), Some("Promo Artist"), Some(title), seed);
            zw.start_file(name, opts).unwrap();
            zw.write_all(&fs::read(&p).unwrap()).unwrap();
        }
        zw.finish().unwrap();
    }

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ambiguous_zip_policy: AmbiguousZipPolicy::AskBeforeExtracting,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let pass =
        run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(pass.sample_packs_extracted, 1);
    assert_eq!(pass.sorted_count, 3);
    assert_eq!(pass.ambiguous_zips_queued, 1);

    // 24-bit >8MB WAV pack landed in SAMPLEPACKS\, NOT music library
    assert!(output_dir
        .join("SAMPLEPACKS")
        .join("Heavy_24bit_Loops")
        .join("Alpha_Loop.wav")
        .is_file());
    assert!(output_dir
        .join("MUSIC")
        .join("Tech House")
        .join("DJ Nova - Warehouse (Extended Mix).mp3")
        .is_file());

    // Ambiguous ZIP is queued and can be resolved into SAMPLEPACKS\ cleanly
    let ambiguous = db.list_ambiguous_zips().unwrap();
    assert_eq!(ambiguous.len(), 1);
    resolve_ambiguous_zip(
        ambiguous[0].id,
        ZipKind::SamplePack,
        &config,
        &db,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert!(db.list_ambiguous_zips().unwrap().is_empty());
    assert!(output_dir
        .join("SAMPLEPACKS")
        .join("Mystery_Four")
        .join("Alpha.wav")
        .is_file());
}

#[test]
fn multi_library_db_switch_isolates_tracks_and_preserves_each_library() {
    let tmp = TempDir::new().unwrap();
    let watch_a = tmp.path().join("WatchA");
    let watch_b = tmp.path().join("WatchB");
    let out_a = tmp.path().join("LibClub");
    let out_b = tmp.path().join("LibWeddings");
    fs::create_dir_all(&watch_a).unwrap();
    fs::create_dir_all(&watch_b).unwrap();
    fs::create_dir_all(&out_a).unwrap();
    fs::create_dir_all(&out_b).unwrap();

    let db_a_path = tmp.path().join("catalog.db");
    let db_b_path = tmp.path().join("libraries").join("lib_weddings.db");

    // 1. Library A: sort a Techno track into LibClub
    write_synthetic_mp3(
        &watch_a.join("club_cut.mp3"),
        Some("Techno"),
        Some("Club DJ"),
        Some("Peak"),
        0x81,
    );
    let mut cfg = AppConfig {
        watch_dir: Some(watch_a.clone()),
        output_dir: Some(out_a.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        remember_watch_dir_per_library: false,
        ..Default::default()
    };
    cfg.ensure_default_library_profile();

    let db = CatalogDb::open(&db_a_path).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(db.list_tracks(TrackFilter::All, "", None, 100).unwrap().len(), 1);

    // 2. Switch to Library B (out_b): remembers current watch folder when remember_watch_dir_per_library == false
    let prof_b = cfg.activate_profile_for_output_dir(&out_b);
    assert_eq!(cfg.watch_dir, Some(watch_a.clone()));
    assert_ne!(prof_b.id, "default");
    db.switch_to_file(&db_b_path).unwrap();
    assert!(db
        .list_tracks(TrackFilter::All, "", None, 100)
        .unwrap()
        .is_empty());

    // Process a Wedding track in Library B
    write_synthetic_mp3(
        &watch_a.join("first_dance.mp3"),
        Some("Pop"),
        Some("Artist B"),
        Some("Dance"),
        0x82,
    );
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    let tracks_b = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    assert_eq!(tracks_b.len(), 1);
    assert_eq!(tracks_b[0].genre, "Pop");

    // Quick track count inspection on inactive Library A DB reports 1 track
    assert_eq!(CatalogDb::quick_track_count_for_db_file(&db_a_path), Some(1));

    // 3. Switch back to Library A with remember_watch_dir_per_library enabled -> restores LibA tracks cleanly
    cfg.remember_watch_dir_per_library = true;
    cfg.watch_dir = Some(watch_b.clone());
    cfg.activate_profile_for_output_dir(&out_a);
    assert_eq!(cfg.watch_dir, Some(watch_a.clone()));
    db.switch_to_file(&db_a_path).unwrap();
    let tracks_a = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    assert_eq!(tracks_a.len(), 1);
    assert_eq!(tracks_a[0].genre, "Techno");
}

#[test]
fn multi_genre_filter_and_exclude_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(
        &watch.join("tech_house_cut.mp3"),
        Some("Tech House"),
        Some("Groove"),
        Some("Roller"),
        0x91,
    );
    write_synthetic_mp3(
        &watch.join("techno_cut.mp3"),
        Some("Techno"),
        Some("Warehouse"),
        Some("Strobe"),
        0x92,
    );
    write_synthetic_mp3(
        &watch.join("dnb_cut.mp3"),
        Some("Drum & Bass"),
        Some("Break"),
        Some("Amen"),
        0x93,
    );

    let mut cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    // 1. Single-genre filter
    let single = db
        .list_tracks_filtered_multi(
            TrackFilter::All,
            "",
            &["Techno".to_string()],
            false,
            false,
            100,
        )
        .unwrap();
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].genre, "Techno");

    // 2. Multi-genre OR filter
    let multi = db
        .list_tracks_filtered_multi(
            TrackFilter::All,
            "",
            &["Tech House".to_string(), "Techno".to_string()],
            false,
            false,
            100,
        )
        .unwrap();
    assert_eq!(multi.len(), 2);
    assert!(multi.iter().any(|t| t.genre == "Tech House"));
    assert!(multi.iter().any(|t| t.genre == "Techno"));

    // 3. Inverted exclude filter (NOT IN)
    let excluded = db
        .list_tracks_filtered_multi(
            TrackFilter::All,
            "",
            &["Techno".to_string()],
            true,
            false,
            100,
        )
        .unwrap();
    assert_eq!(excluded.len(), 2);
    assert!(excluded.iter().all(|t| t.genre != "Techno"));
    assert!(excluded.iter().any(|t| t.genre == "Tech House"));
    assert!(excluded.iter().any(|t| t.genre == "Drum & Bass"));

    // 4. Empty genre filter returns all tracks even when exclude flag is true
    let all = db
        .list_tracks_filtered_multi(TrackFilter::All, "", &[], true, false, 100)
        .unwrap();
    assert_eq!(all.len(), 3);

    // 5. Recent genre helper deduplicates (case-insensitive) and caps at 6 entries
    for genre in [
        "House",
        "Techno",
        "Trance",
        "Breaks",
        "Ambient",
        "Dubstep",
        "Drum & Bass",
        "techno",
    ] {
        cfg.record_recent_genre(genre);
    }
    assert_eq!(cfg.recent_assigned_genres.len(), 6);
    assert_eq!(cfg.recent_assigned_genres[0], "techno");
    assert_eq!(cfg.recent_assigned_genres[1], "Drum & Bass");
    assert!(!cfg
        .recent_assigned_genres
        .iter()
        .skip(1)
        .any(|g| g.eq_ignore_ascii_case("Techno")));
}

#[test]
fn rescan_db_backfills_missing_bpm_from_filename_and_duration() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let genre_dir = out.join("Techno");
    fs::create_dir_all(&genre_dir).unwrap();

    let track_path = genre_dir.join("club_track_128bpm.mp3");
    write_synthetic_mp3(
        &track_path,
        Some("Techno"),
        Some("DJ Test"),
        Some("Club Cut"),
        0x9A,
    );
    let file_size = fs::metadata(&track_path).unwrap().len();

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    db.insert_track(&muz_core::db::NewTrack {
        file_path: track_path.to_string_lossy().to_string(),
        original_path: track_path.to_string_lossy().to_string(),
        source_zip: None,
        file_name: "club_track_128bpm.mp3".to_string(),
        extension: "mp3".to_string(),
        file_size,
        blake3_hash: None,
        genre: "Techno".to_string(),
        genre_source: "ID3 Tag".to_string(),
        raw_tag_genre: Some("Techno".to_string()),
        artist: Some("DJ Test".to_string()),
        title: Some("Club Cut".to_string()),
        album: None,
        bpm: None,
        duration_secs: None,
        comment: None,
        musical_key: None,
        file_mtime: None,
        bitrate_kbps: None,
        sample_rate_hz: None,
        audio_fp: None,
        status: muz_core::db::TrackStatus::Sorted,
        duplicate_of_path: None,
        dupe_reason: None,
        batch_id: "legacy_row".to_string(),
    })
    .unwrap();

    let genre_engine = GenreEngine::new(&default_genre_aliases());
    rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();

    let tracks = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].bpm, Some(128.0));
    assert!(
        tracks[0].duration_secs.is_some_and(|d| d > 0.0),
        "expected duration_secs to be backfilled, got {:?}",
        tracks[0].duration_secs
    );
}

#[test]
fn playlist_crud_copy_export_numbered_m3u8_and_sets_ignored_by_rescan() {
    let tmp = tempfile::tempdir().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(
        &watch.join("opener.mp3"),
        Some("House"),
        Some("DJ Alpha"),
        Some("Warmup"),
        0xA1,
    );
    write_synthetic_mp3(
        &watch.join("peak.mp3"),
        Some("Techno"),
        Some("DJ Beta"),
        Some("Peak Hour"),
        0xA2,
    );
    write_synthetic_mp3(
        &watch.join("closer.mp3"),
        Some("Trance"),
        Some("DJ Gamma"),
        Some("Sunrise"),
        0xA3,
    );

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let all_tracks = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    assert_eq!(all_tracks.len(), 3);
    let id_opener = all_tracks
        .iter()
        .find(|t| t.file_name == "opener.mp3")
        .unwrap()
        .id;
    let id_peak = all_tracks
        .iter()
        .find(|t| t.file_name == "peak.mp3")
        .unwrap()
        .id;
    let id_closer = all_tracks
        .iter()
        .find(|t| t.file_name == "closer.mp3")
        .unwrap()
        .id;

    // Create playlist with deduplicated input and then reorder it (closer, peak, opener)
    let pl_id = db
        .create_playlist("Friday Club Set", &[id_opener, id_peak, id_opener])
        .unwrap();
    db.save_playlist_items(pl_id, &[id_closer, id_peak, id_opener])
        .unwrap();
    db.rename_playlist(pl_id, "Saturday Warehouse").unwrap();

    let summaries = db.list_playlists().unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].name, "Saturday Warehouse");
    assert_eq!(summaries[0].track_count, 3);

    let loaded = db.get_playlist_tracks(pl_id).unwrap();
    assert_eq!(
        loaded.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![id_closer, id_peak, id_opener]
    );

    // Export in Copy mode to <out>/SETS/<Playlist Name>
    let sets_parent = out.join("SETS");
    let summary = muz_core::export_playlist(
        &db,
        &muz_core::PlaylistExportOptions {
            playlist_name: "Saturday Warehouse".to_string(),
            track_ids: vec![id_closer, id_peak, id_opener],
            dest_parent_dir: sets_parent.clone(),
            mode: muz_core::PlaylistExportMode::Copy,
            prefix_track_numbers: true,
            write_m3u8: true,
            overwrite_existing: false,
        },
        |_, _, _| {},
    )
    .unwrap();

    assert_eq!(summary.exported_count, 3);
    assert_eq!(summary.failed_count, 0);
    assert_eq!(summary.export_dir, sets_parent.join("Saturday Warehouse"));
    assert!(summary.export_dir.join("01 - closer.mp3").is_file());
    assert!(summary.export_dir.join("02 - peak.mp3").is_file());
    assert!(summary.export_dir.join("03 - opener.mp3").is_file());

    // Original library tracks remain intact in their genre folders
    assert!(out.join("MUSIC").join("House").join("opener.mp3").is_file());
    assert!(out.join("MUSIC").join("Techno").join("peak.mp3").is_file());
    assert!(out.join("MUSIC").join("Trance").join("closer.mp3").is_file());

    // Verify .m3u8 file order matches exact playlist order
    let m3u8_path = summary.m3u8_path.unwrap();
    let m3u8_text = fs::read_to_string(&m3u8_path).unwrap();
    assert!(m3u8_text.starts_with("#EXTM3U\n"));
    let lines: Vec<&str> = m3u8_text.lines().collect();
    assert_eq!(
        lines.iter().filter(|l| !l.starts_with('#')).copied().collect::<Vec<_>>(),
        vec!["01 - closer.mp3", "02 - peak.mp3", "03 - opener.mp3"]
    );

    // Rescan DB must skip top-level SETS/ so exported tracks are not added as a fake "SETS" genre
    let genre_engine = GenreEngine::new(&default_genre_aliases());
    let rescan = rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();
    assert_eq!(rescan.added_tracks, 0);
    let genres_after = db.genre_counts().unwrap();
    assert!(!genres_after
        .iter()
        .any(|g| g.genre.eq_ignore_ascii_case("SETS")));
}

#[test]
fn playlist_move_export_moves_files_and_removes_from_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    let usb_dest = tmp.path().join("custom_usb");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&usb_dest).unwrap();

    write_synthetic_mp3(
        &watch.join("alpha.mp3"),
        Some("House"),
        Some("Artist 1"),
        Some("Alpha"),
        0xB1,
    );
    write_synthetic_mp3(
        &watch.join("beta.mp3"),
        Some("Techno"),
        Some("Artist 2"),
        Some("Beta"),
        0xB2,
    );

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let all_tracks = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    let id_alpha = all_tracks
        .iter()
        .find(|t| t.file_name == "alpha.mp3")
        .unwrap()
        .id;
    let id_beta = all_tracks
        .iter()
        .find(|t| t.file_name == "beta.mp3")
        .unwrap()
        .id;

    let pl_id = db
        .create_playlist("USB Club Bag", &[id_beta, id_alpha])
        .unwrap();

    let summary = muz_core::export_playlist(
        &db,
        &muz_core::PlaylistExportOptions {
            playlist_name: "USB Club Bag".to_string(),
            track_ids: vec![id_beta, id_alpha],
            dest_parent_dir: usb_dest.clone(),
            mode: muz_core::PlaylistExportMode::Move,
            prefix_track_numbers: true,
            write_m3u8: false,
            overwrite_existing: false,
        },
        |_, _, _| {},
    )
    .unwrap();

    assert_eq!(summary.exported_count, 2);
    assert!(summary.export_dir.join("01 - beta.mp3").is_file());
    assert!(summary.export_dir.join("02 - alpha.mp3").is_file());
    assert!(!out.join("MUSIC").join("House").join("alpha.mp3").exists());
    assert!(!out.join("MUSIC").join("Techno").join("beta.mp3").exists());
    assert!(db
        .list_tracks(TrackFilter::All, "", None, 100)
        .unwrap()
        .is_empty());
    assert!(db.get_playlist_tracks(pl_id).unwrap().is_empty());
}

#[test]
fn batch_playlist_export_handles_collisions_and_shared_move_tracks() {
    let tmp = tempfile::tempdir().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    let copy_dest = tmp.path().join("usb_copy");
    let move_dest = tmp.path().join("usb_move");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&copy_dest).unwrap();
    fs::create_dir_all(&move_dest).unwrap();

    write_synthetic_mp3(
        &watch.join("shared.mp3"),
        Some("House"),
        Some("Artist A"),
        Some("Shared"),
        0xD1,
    );
    write_synthetic_mp3(
        &watch.join("peak.mp3"),
        Some("Techno"),
        Some("Artist B"),
        Some("Peak"),
        0xD2,
    );

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let all_tracks = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    let id_shared = all_tracks
        .iter()
        .find(|t| t.file_name == "shared.mp3")
        .unwrap()
        .id;
    let id_peak = all_tracks
        .iter()
        .find(|t| t.file_name == "peak.mp3")
        .unwrap()
        .id;

    // 1. Copy batch: includes colliding sanitized folder names + empty playlist skipped
    let copy_summary = muz_core::export_playlists_batch(
        &db,
        &muz_core::BatchPlaylistExportOptions {
            playlists: vec![
                muz_core::BatchPlaylistExportItem {
                    playlist_name: "House / Tech".to_string(),
                    track_ids: vec![id_shared],
                },
                muz_core::BatchPlaylistExportItem {
                    playlist_name: "House : Tech".to_string(),
                    track_ids: vec![id_peak],
                },
                muz_core::BatchPlaylistExportItem {
                    playlist_name: "Empty Set".to_string(),
                    track_ids: vec![],
                },
            ],
            dest_parent_dir: copy_dest.clone(),
            mode: muz_core::PlaylistExportMode::Copy,
            prefix_track_numbers: true,
            write_m3u8: true,
            overwrite_existing: false,
        },
        |_, _, _| {},
    )
    .unwrap();

    assert_eq!(copy_summary.playlists_exported, 2);
    assert_eq!(copy_summary.playlists_skipped_empty, 1);
    assert_eq!(copy_summary.exported_count, 2);
    assert_eq!(copy_summary.failed_count, 0);
    assert!(copy_dest
        .join("House - Tech")
        .join("01 - shared.mp3")
        .is_file());
    assert!(copy_dest
        .join("House - Tech")
        .join("House - Tech.m3u8")
        .is_file());
    assert!(copy_dest
        .join("House - Tech (2)")
        .join("01 - peak.mp3")
        .is_file());
    assert!(!copy_dest.join("Empty Set").exists());

    // 2. Move batch: shared.mp3 appears in BOTH playlists and must succeed in both sets
    let move_summary = muz_core::export_playlists_batch(
        &db,
        &muz_core::BatchPlaylistExportOptions {
            playlists: vec![
                muz_core::BatchPlaylistExportItem {
                    playlist_name: "Crate One".to_string(),
                    track_ids: vec![id_shared, id_peak],
                },
                muz_core::BatchPlaylistExportItem {
                    playlist_name: "Crate Two".to_string(),
                    track_ids: vec![id_shared],
                },
            ],
            dest_parent_dir: move_dest.clone(),
            mode: muz_core::PlaylistExportMode::Move,
            prefix_track_numbers: false,
            write_m3u8: false,
            overwrite_existing: false,
        },
        |_, _, _| {},
    )
    .unwrap();

    assert_eq!(move_summary.playlists_exported, 2);
    assert_eq!(move_summary.exported_count, 3);
    assert_eq!(move_summary.failed_count, 0);
    assert!(move_dest.join("Crate One").join("shared.mp3").is_file());
    assert!(move_dest.join("Crate One").join("peak.mp3").is_file());
    assert!(move_dest.join("Crate Two").join("shared.mp3").is_file());
    assert!(db
        .list_tracks(TrackFilter::All, "", None, 100)
        .unwrap()
        .is_empty());
}

#[test]
fn first_scan_moves_aged_mp3_immediately_even_with_nonzero_stability_delay() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    let mp3 = watch.join("ready_already.mp3");
    write_synthetic_mp3(&mp3, Some("Techno"), Some("Artist"), Some("Ready"), 0xC1);
    {
        let file = OpenOptions::new().write(true).open(&mp3).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
            .unwrap();
    }

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 5,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let summary =
        run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(summary.sorted_count, 1);
    assert_eq!(summary.waiting_on_downloads, 0);
    assert!(!mp3.exists());
    assert!(out
        .join("MUSIC")
        .join("Techno")
        .join("ready_already.mp3")
        .is_file());
}

#[test]
fn broken_and_unreadable_zips_salvage_valid_tracks_move_to_errored_and_dont_block_others() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    let stage = tmp.path().join("stage");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&stage).unwrap();

    // 1. Unreadable / truncated ZIP file
    let corrupt_zip = watch.join("01_unreadable.zip");
    fs::write(&corrupt_zip, b"NOT A REAL ZIP FILE CORRUPT HEADER").unwrap();

    // 2. Partially broken music ZIP (entry 1 valid Techno, entry 2 corrupted payload)
    let good_in_zip = stage.join("good_track.mp3");
    let bad_in_zip = stage.join("corrupt_track.mp3");
    write_synthetic_mp3(&good_in_zip, Some("Techno"), Some("OkArt"), Some("Good"), 0x1A);
    write_synthetic_mp3(&bad_in_zip, Some("House"), Some("BadArt"), Some("Broken"), 0x7E);

    let partial_zip = watch.join("02_partial_broken.zip");
    {
        let f = File::create(&partial_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zw.start_file("good_track.mp3", opts).unwrap();
        zw.write_all(&fs::read(&good_in_zip).unwrap()).unwrap();
        zw.start_file("corrupt_track.mp3", opts).unwrap();
        zw.write_all(&fs::read(&bad_in_zip).unwrap()).unwrap();
        zw.finish().unwrap();
    }
    // Flip a payload byte inside the 2nd stored entry (`0x7E` repeated) so CRC32 fails on entry 2 only
    {
        let mut raw = fs::read(&partial_zip).unwrap();
        let marker = [0x7Eu8; 16];
        let pos = raw
            .windows(marker.len())
            .rposition(|w| w == marker)
            .expect("stored entry payload marker should exist in test ZIP");
        raw[pos + 4] ^= 0xFF;
        fs::write(&partial_zip, raw).unwrap();
    }

    // 3. Valid ZIP containing a Beatport-style track name with illegal Windows `?` character
    let illegal_name_track = stage.join("safe_source.mp3");
    write_synthetic_mp3(&illegal_name_track, Some("Deep House"), Some("DJ Q"), Some("What"), 0x2C);
    let beatport_zip = watch.join("03_beatport_question_mark.zip");
    {
        let f = File::create(&beatport_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("DJ Q - Ready? (Original Mix).mp3", opts).unwrap();
        zw.write_all(&fs::read(&illegal_name_track).unwrap()).unwrap();
        zw.finish().unwrap();
    }

    // 4. Healthy sibling loose MP3 that must NOT be blocked by broken ZIPs
    let sibling_mp3 = watch.join("04_healthy_sibling.mp3");
    write_synthetic_mp3(&sibling_mp3, Some("Trance"), Some("Sibling"), Some("Healthy"), 0x3D);

    let cfg = AppConfig {
        watch_dir: Some(watch.clone()),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    let summary =
        run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    // Unreadable ZIP + partial ZIP both quarantined to ERRORED; valid tracks & healthy ZIP extracted cleanly
    assert_eq!(summary.errored_zips_moved, 2);
    assert_eq!(summary.sorted_count, 3); // good_track + Beatport track + sibling_mp3
    assert!(!corrupt_zip.exists());
    assert!(!partial_zip.exists());
    assert!(out.join("ERRORED").join("01_unreadable.zip").is_file());
    assert!(out.join("ERRORED").join("02_partial_broken.zip").is_file());

    // Salvaged entry from partial ZIP + sanitized Beatport track + sibling loose MP3 all landed in MUSIC\
    assert!(out.join("MUSIC").join("Techno").join("good_track.mp3").is_file());
    assert!(!out.join("MUSIC").join("House").join("corrupt_track.mp3").exists());
    assert!(out
        .join("MUSIC")
        .join("Deep House")
        .join("DJ Q - Ready_ (Original Mix).mp3")
        .is_file());
    assert!(out
        .join("MUSIC")
        .join("Trance")
        .join("04_healthy_sibling.mp3")
        .is_file());
    assert!(!sibling_mp3.exists());

    // Only the clean ZIP enters ZIP Cleanup; broken ones went straight to ERRORED
    let pending = db.list_pending_zips().unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].zip_path.ends_with("03_beatport_question_mark.zip"));

    // Subsequent DB rescan must NOT index ERRORED\ files
    let genre_engine = GenreEngine::new(&default_genre_aliases());
    let rescan = rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();
    assert_eq!(rescan.added_tracks, 0);
}

#[test]
fn tidy_output_folders_moves_legacy_genres_into_music_merges_and_updates_db() {
    let tmp = TempDir::new().unwrap();
    let out = tmp.path().join("out");
    let legacy_techno = out.join("Techno");
    let legacy_house = out.join("House");
    let music_house = out.join("MUSIC").join("House");
    let dupes_dir = out.join("DUPES");
    let loops_dir = out.join("LOOPS");
    let sets_dir = out.join("SETS");
    let apps_dir = out.join("APPS");
    for d in [&legacy_techno, &legacy_house, &music_house, &dupes_dir, &loops_dir, &sets_dir, &apps_dir] {
        fs::create_dir_all(d).unwrap();
    }

    let p_techno = legacy_techno.join("peak.mp3");
    let p_house_legacy = legacy_house.join("classic.mp3");
    let p_house_music = music_house.join("modern.mp3");
    let p_dupe = dupes_dir.join("dupe_cut.mp3");
    write_synthetic_mp3(&p_techno, Some("Techno"), Some("A"), Some("Peak"), 0x41);
    write_synthetic_mp3(&p_house_legacy, Some("House"), Some("B"), Some("Classic"), 0x42);
    write_synthetic_mp3(&p_house_music, Some("House"), Some("C"), Some("Modern"), 0x43);
    write_synthetic_mp3(&p_dupe, Some("House"), Some("D"), Some("Dupe"), 0x44);
    fs::write(loops_dir.join("kick.wav"), b"RIFF0000").unwrap();
    fs::write(sets_dir.join("set.m3u8"), b"#EXTM3U\n").unwrap();
    fs::write(apps_dir.join("readme.txt"), b"app").unwrap();

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let genre_engine = GenreEngine::new(&default_genre_aliases());
    rescan_library_database(&db, Some(&out), &genre_engine, true).unwrap();

    // Save a playlist before tidying to confirm track IDs & playlist links survive (5 synced files incl. LOOPS/kick.wav)
    let all_before = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    assert_eq!(all_before.len(), 5);
    let techno_id = all_before
        .iter()
        .find(|t| t.file_name == "peak.mp3")
        .unwrap()
        .id;
    let pl_id = db.create_playlist("Afterhours", &[techno_id]).unwrap();
    assert_eq!(muz_core::count_legacy_root_genre_folders(&out), 2);
    assert!(!db.list_activity(50).unwrap().is_empty());

    let tidy = muz_core::tidy_output_folders_into_music(&db, &out).unwrap();
    assert_eq!(tidy.folders_moved, 2);
    assert_eq!(tidy.files_moved, 2);
    assert_eq!(tidy.db_rows_updated, 2);
    assert!(tidy.errors.is_empty());
    assert_eq!(muz_core::count_legacy_root_genre_folders(&out), 0);

    // Legacy genre folders moved under MUSIC\ (House merged alongside existing modern.mp3)
    assert!(!legacy_techno.exists());
    assert!(!legacy_house.exists());
    assert!(out.join("MUSIC").join("Techno").join("peak.mp3").is_file());
    assert!(out.join("MUSIC").join("House").join("classic.mp3").is_file());
    assert!(out.join("MUSIC").join("House").join("modern.mp3").is_file());

    // Utility folders stayed untouched at root
    assert!(dupes_dir.join("dupe_cut.mp3").is_file());
    assert!(loops_dir.join("kick.wav").is_file());
    assert!(sets_dir.join("set.m3u8").is_file());
    assert!(apps_dir.join("readme.txt").is_file());

    // DB track paths updated & playlist preserved; subsequent DB rescan finds 0 broken tracks
    let peak_after = db.get_track_by_id(techno_id).unwrap().unwrap();
    assert_eq!(
        Path::new(&peak_after.file_path),
        out.join("MUSIC").join("Techno").join("peak.mp3").as_path()
    );
    assert_eq!(db.get_playlist_tracks(pl_id).unwrap().len(), 1);
    let post_rescan = rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();
    assert_eq!(post_rescan.removed_tracks, 0);
    assert_eq!(post_rescan.added_tracks, 0);

    // Clear Activity Log empties activity_log without touching tracks or Undo tracking
    let cleared = db.clear_activity_log().unwrap();
    assert!(cleared > 0);
    assert!(db.list_activity(50).unwrap().is_empty());
    assert_eq!(db.list_tracks(TrackFilter::All, "", None, 100).unwrap().len(), 5);
}

#[test]
fn in_place_library_indexes_tags_without_folder_bias_and_refreshes_on_change() {
    let tmp = TempDir::new().unwrap();
    let dj_dir = tmp.path().join("RekordboxCollection");
    let crate_dir = dj_dir.join("2024 Promos").join("Crate A");
    let serato_dir = dj_dir.join("_Serato_").join("Subcrates");
    fs::create_dir_all(&crate_dir).unwrap();
    fs::create_dir_all(&serato_dir).unwrap();

    let tagged_mp3 = crate_dir.join("Techno - Peak Cut.mp3");
    let untagged_wav = crate_dir.join("House - Unlabeled Roller.wav");
    let serato_mp3 = serato_dir.join("ignored_serato_temp.mp3");

    // Parent folder is "Crate A", filename contains "Techno", but embedded tag is "Melodic House & Techno".
    write_synthetic_mp3(
        &tagged_mp3,
        Some("Melodic House & Techno"),
        Some("Artist One"),
        Some("Peak Cut"),
        0x11,
    );
    // Filename contains "House", but embedded genre tag is blank -> must be marked Unknown/Untagged.
    write_synthetic_wav(&untagged_wav, None, 0x22);
    // Inside _Serato_ system directory -> must be skipped completely.
    write_synthetic_mp3(&serato_mp3, Some("Trance"), Some("Sys"), Some("Skip"), 0x33);

    let db = CatalogDb::open(&tmp.path().join("dj_catalog.db")).unwrap();
    let genre_engine = GenreEngine::new(&default_genre_aliases());

    let synced = muz_core::sync_in_place_library(&dj_dir, &genre_engine, &db, |_, _, _| {}).unwrap();
    assert_eq!(synced, 2);

    let tracks = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(tracks.len(), 2);

    let mp3_row = tracks.iter().find(|t| t.file_name == "Techno - Peak Cut.mp3").unwrap();
    assert_eq!(mp3_row.genre, "Melodic House & Techno");
    assert_eq!(mp3_row.status, muz_core::db::TrackStatus::Sorted);
    assert_eq!(Path::new(&mp3_row.file_path), tagged_mp3.as_path());

    let wav_row = tracks
        .iter()
        .find(|t| t.file_name == "House - Unlabeled Roller.wav")
        .unwrap();
    assert_eq!(wav_row.genre, "UNKNOWN");
    assert_eq!(wav_row.status, muz_core::db::TrackStatus::Unknown);
    assert_eq!(wav_row.genre_source, "Untagged");

    // Re-running without changes skips already-indexed files.
    let synced_again =
        muz_core::sync_in_place_library(&dj_dir, &genre_engine, &db, |_, _, _| {}).unwrap();
    assert_eq!(synced_again, 0);

    // Simulate external tag edit (e.g. in Rekordbox/Mp3tag) with a different string length so size changes.
    muz_core::rewrite_audio_genre_tag(&tagged_mp3, "Progressive House (Extended)").unwrap();

    let synced_after_edit =
        muz_core::sync_in_place_library(&dj_dir, &genre_engine, &db, |_, _, _| {}).unwrap();
    assert_eq!(synced_after_edit, 1);

    let refreshed = db.get_track_by_id(mp3_row.id).unwrap().unwrap();
    assert_eq!(refreshed.genre, "Progressive House (Extended)");
}

#[test]
fn in_place_mode_genre_reassign_edit_tags_regene_and_ai_comment_never_move_files() {
    let tmp = TempDir::new().unwrap();
    let dj_dir = tmp.path().join("SeratoUSB");
    let crate_a = dj_dir.join("Warmup");
    fs::create_dir_all(&crate_a).unwrap();

    let mp3_path = crate_a.join("groove.mp3");
    let wav_path = crate_a.join("roller.wav");
    write_synthetic_mp3(&mp3_path, Some("Deep House"), Some("DJ A"), Some("Groove"), 0x41);
    write_synthetic_wav(&wav_path, Some("Breaks"), 0x42);

    let db = CatalogDb::open(&tmp.path().join("dj.db")).unwrap();
    let genre_engine = GenreEngine::new(&default_genre_aliases());
    muz_core::sync_in_place_library(&dj_dir, &genre_engine, &db, |_, _, _| {}).unwrap();

    let tracks = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    let mp3_id = tracks.iter().find(|t| t.file_name == "groove.mp3").unwrap().id;
    let wav_id = tracks.iter().find(|t| t.file_name == "roller.wav").unwrap().id;

    // 1. In-place genre reassignment preserves file path and writes embedded tag.
    let kept_path = muz_core::reassign_track_genre_with_mode(
        &db,
        Some(&dj_dir),
        mp3_id,
        "Organic House / Downtempo",
        muz_core::LibraryMode::InPlaceTagger,
    )
    .unwrap();
    assert_eq!(kept_path, mp3_path);
    assert!(mp3_path.is_file());
    let mp3_meta = muz_core::extract_metadata(
        &mp3_path,
        &genre_engine,
        muz_core::MetadataHints::default(),
    );
    assert_eq!(mp3_meta.raw_genre.as_deref(), Some("Organic House / Downtempo"));

    // 2. Single-track Edit Tags updates all 7 fields in place.
    let single_edit = muz_core::edit_tracks_tags(
        &db,
        &[mp3_id],
        &muz_core::TagEditPatch {
            genre: muz_core::TagFieldEdit::Set("Afro House".to_string()),
            artist: muz_core::TagFieldEdit::Set("Sol Artist".to_string()),
            title: muz_core::TagFieldEdit::Set("Sunrise Mix".to_string()),
            album: muz_core::TagFieldEdit::Set("Summer EP".to_string()),
            bpm: muz_core::TagFieldEdit::Set("122.5".to_string()),
            musical_key: muz_core::TagFieldEdit::Set("8A".to_string()),
            comment: muz_core::TagFieldEdit::Set("Peak opener".to_string()),
        },
    );
    assert!(single_edit[0].success);
    let mp3_row = db.get_track_by_id(mp3_id).unwrap().unwrap();
    assert_eq!(mp3_row.genre, "Afro House");
    assert_eq!(mp3_row.artist.as_deref(), Some("Sol Artist"));
    assert_eq!(mp3_row.title.as_deref(), Some("Sunrise Mix"));
    assert_eq!(mp3_row.album.as_deref(), Some("Summer EP"));
    assert_eq!(mp3_row.bpm, Some(122.5));
    assert_eq!(mp3_row.musical_key.as_deref(), Some("8A"));
    assert_eq!(mp3_row.comment.as_deref(), Some("Peak opener"));
    assert_eq!(Path::new(&mp3_row.file_path), mp3_path.as_path());

    // 3. Bulk Edit Tags preserves untouched fields (`Keep`) across tracks.
    let bulk_edit = muz_core::edit_tracks_tags(
        &db,
        &[mp3_id, wav_id],
        &muz_core::TagEditPatch {
            album: muz_core::TagFieldEdit::Set("Crate 2026".to_string()),
            ..Default::default()
        },
    );
    assert!(bulk_edit.iter().all(|r| r.success));
    let mp3_after_bulk = db.get_track_by_id(mp3_id).unwrap().unwrap();
    assert_eq!(mp3_after_bulk.album.as_deref(), Some("Crate 2026"));
    assert_eq!(mp3_after_bulk.title.as_deref(), Some("Sunrise Mix"));
    let wav_after_bulk = db.get_track_by_id(wav_id).unwrap().unwrap();
    assert_eq!(wav_after_bulk.album.as_deref(), Some("Crate 2026"));
    assert_eq!(wav_after_bulk.genre, "Breaks");

    // 4. Re-genre Apply in In-Place mode writes tag without moving or creating MUSIC\.
    db.upsert_regene_proposal(&ReGenreProposal {
        track_id: wav_id,
        current_genre: "Breaks".to_string(),
        proposed_genre: "Drum & Bass".to_string(),
        confidence: 0.91,
        runner_ups: vec![],
        analyzer_model: "MockEffNet".to_string(),
        decision: ReGenreDecision::Approved,
    })
    .unwrap();
    let apply_res = muz_core::apply_approved_regene_proposals_with_mode(&db, Some(&dj_dir), false).unwrap();
    assert_eq!(apply_res.len(), 1);
    assert!(apply_res[0].success);
    assert_eq!(apply_res[0].new_path.as_deref(), Some(wav_path.as_path()));
    assert!(wav_path.is_file());
    let wav_after_regene = db.get_track_by_id(wav_id).unwrap().unwrap();
    assert_eq!(wav_after_regene.genre, "Drum & Bass");

    // 5. AI Comment tagging appends [AI?] idempotently and creates no AI_GENERATED folder.
    let ai_res1 = muz_core::tag_tracks_as_ai_in_place(&db, &[mp3_id]);
    assert!(ai_res1[0].success);
    let ai_res2 = muz_core::tag_tracks_as_ai_in_place(&db, &[mp3_id]);
    assert!(ai_res2[0].success);
    let mp3_after_ai = db.get_track_by_id(mp3_id).unwrap().unwrap();
    assert_eq!(mp3_after_ai.comment.as_deref(), Some("Peak opener [AI?]"));

    // 6. Organizer pass is hard-blocked in InPlaceTagger mode and no organizer buckets exist.
    let mut cfg = AppConfig {
        watch_dir: Some(dj_dir.clone()),
        output_dir: Some(dj_dir.clone()),
        library_mode: muz_core::LibraryMode::InPlaceTagger,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let mut stab = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    let blocked = run_processing_pass(&cfg, &db, &mut stab, &cancel, None, |_| {});
    assert!(blocked.is_err());
    cfg.watch_dir = None;

    assert!(!dj_dir.join("MUSIC").exists());
    assert!(!dj_dir.join("DUPES").exists());
    assert!(!dj_dir.join("UNKNOWN").exists());
    assert!(!dj_dir.join("AI_GENERATED").exists());
}

#[test]
fn rewrite_audio_tags_preserves_serato_geob_and_traktor_priv_frames() {
    use lofty::config::ParseOptions;
    use lofty::file::AudioFile;
    use lofty::id3::v2::{BinaryFrame, Frame, FrameId, Id3v2Tag, PrivateFrame};
    use std::borrow::Cow;

    let tmp = TempDir::new().unwrap();
    let mp3_path = tmp.path().join("serato_traktor.mp3");
    write_synthetic_mp3(&mp3_path, None, Some("Deck DJ"), Some("Cue Track"), 0x55);

    let serato_payload = b"application/octet-stream\0\0Serato Markers2\0\x01\x01SERATO_CUE_BYTES_12345".to_vec();
    let traktor_payload = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x42, 0x99];

    let mut id3v2 = Id3v2Tag::default();
    id3v2.set_artist("Deck DJ".to_string());
    id3v2.set_title("Cue Track".to_string());
    id3v2.set_genre("House".to_string());
    id3v2.insert(Frame::Binary(BinaryFrame::new(
        FrameId::Valid(Cow::Borrowed("GEOB")),
        serato_payload.clone(),
    )));
    id3v2.insert(Frame::Private(PrivateFrame::new(
        "http://www.native-instruments.com/traktor".to_string(),
        traktor_payload.clone(),
    )));
    id3v2.save_to_path(&mp3_path, WriteOptions::default()).unwrap();

    // Update Genre, BPM, Key, and Comment through MuzJetter's tag writer.
    muz_core::rewrite_audio_tags(
        &mp3_path,
        &muz_core::TagEditPatch {
            genre: muz_core::TagFieldEdit::Set("Tech House".to_string()),
            bpm: muz_core::TagFieldEdit::Set("127".to_string()),
            musical_key: muz_core::TagFieldEdit::Set("6A".to_string()),
            comment: muz_core::TagFieldEdit::Set("Club weapon".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    // Verify edited metadata reads back accurately.
    let meta = muz_core::extract_metadata(
        &mp3_path,
        &GenreEngine::new(&default_genre_aliases()),
        muz_core::MetadataHints::default(),
    );
    assert_eq!(meta.raw_genre.as_deref(), Some("Tech House"));
    assert_eq!(meta.artist.as_deref(), Some("Deck DJ"));
    assert_eq!(meta.title.as_deref(), Some("Cue Track"));
    assert_eq!(meta.bpm, Some(127.0));
    assert_eq!(meta.musical_key.as_deref(), Some("6A"));
    assert_eq!(meta.comment.as_deref(), Some("Club weapon"));

    // Verify raw GEOB (Serato) and PRIV (Traktor) frames survived intact inside the ID3v2 tag.
    let mut f = File::open(&mp3_path).unwrap();
    let mpeg = lofty::mpeg::MpegFile::read_from(&mut f, ParseOptions::new()).unwrap();
    let saved_v2 = mpeg.id3v2().expect("ID3v2 tag present");

    let geob_preserved = saved_v2.into_iter().any(|frame| match frame {
        Frame::Binary(bf) => bf.id().as_str() == "GEOB" && bf.data == serato_payload,
        _ => false,
    });
    let priv_preserved = saved_v2.into_iter().any(|frame| match frame {
        Frame::Private(pf) => {
            pf.owner == "http://www.native-instruments.com/traktor"
                && pf.private_data == traktor_payload
        }
        _ => false,
    });

    assert!(geob_preserved, "Serato GEOB binary frame must be preserved");
    assert!(priv_preserved, "Traktor PRIV frame must be preserved");
}

#[test]
fn organizer_manual_genre_reassign_moves_file_and_writes_genre_tag() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    let src = watch.join("mystery_club_track.mp3");
    write_synthetic_mp3(&src, None, Some("Anon"), Some("Club Track"), 0x61);

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stab = StabilityTracker::new();
    let cfg = AppConfig {
        watch_dir: Some(watch.clone()),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stab, &cancel, None, |_| {}).unwrap();

    let unknown = db.list_tracks(TrackFilter::Unknown, "", None, 10).unwrap();
    assert_eq!(unknown.len(), 1);
    let track_id = unknown[0].id;

    let moved_path = reassign_track_genre(&db, &out, track_id, "Tech House").unwrap();
    assert_eq!(
        moved_path,
        out.join("MUSIC").join("Tech House").join("mystery_club_track.mp3")
    );
    assert!(moved_path.is_file());

    let meta = muz_core::extract_metadata(
        &moved_path,
        &GenreEngine::new(&default_genre_aliases()),
        muz_core::MetadataHints::default(),
    );
    assert_eq!(meta.raw_genre.as_deref(), Some("Tech House"));
    assert_eq!(meta.artist.as_deref(), Some("Anon"));
    assert_eq!(meta.title.as_deref(), Some("Club Track"));
}

struct ZeroOrAiMockAnalyzer;

impl AiAudioAnalyzer for ZeroOrAiMockAnalyzer {
    fn model_name(&self) -> &str {
        "zero-or-ai-mock"
    }

    fn analyze_audio(&self, audio_path: &Path) -> anyhow::Result<AiTrackAnalysis> {
        let name = audio_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let prob = if name.contains("suno") {
            0.91
        } else if name.contains("clean_zero") {
            0.0
        } else {
            0.42
        };
        Ok(AiTrackAnalysis {
            ai_probability: prob,
            peak_freqs_hz: if prob > 0.5 { vec![3100.0] } else { Vec::new() },
            max_residue_db: if prob > 0.5 { 4.0 } else { 0.0 },
            duration_secs: 120.0,
            tag_hint: None,
            evidence: format!("Score {:.1}%", prob * 100.0),
        })
    }
}

#[test]
fn ai_zero_score_hidden_ignore_removes_flag_and_track_ids_scope_targets_selection() {
    let tmp = TempDir::new().unwrap();
    let watch_dir = tmp.path().join("Watch");
    let output_dir = tmp.path().join("Out");
    fs::create_dir_all(&watch_dir).unwrap();

    write_synthetic_mp3(
        &watch_dir.join("suno_flagged.mp3"),
        Some("House"),
        Some("AIArtist"),
        Some("SunoTrack"),
        0x11,
    );
    write_synthetic_mp3(
        &watch_dir.join("clean_zero_track.mp3"),
        Some("Techno"),
        Some("ZeroArtist"),
        Some("CleanZero"),
        0x22,
    );
    write_synthetic_mp3(
        &watch_dir.join("borderline_uncertain.mp3"),
        Some("Trance"),
        Some("BorderArtist"),
        Some("BorderTrack"),
        0x33,
    );

    let config = AppConfig {
        watch_dir: Some(watch_dir.clone()),
        output_dir: Some(output_dir.clone()),
        stability_delay_secs: 0,
        ..Default::default()
    };
    let db = CatalogDb::open_in_memory().unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);

    run_processing_pass(&config, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    // Targeted TrackIds scan should analyze ONLY the selected borderline track first
    let all_tracks = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    assert_eq!(all_tracks.len(), 3);
    let borderline_id = all_tracks
        .iter()
        .find(|t| t.file_name.contains("borderline"))
        .unwrap()
        .id;
    let suno_id = all_tracks
        .iter()
        .find(|t| t.file_name.contains("suno"))
        .unwrap()
        .id;

    let targeted_ai = run_ai_detection_scan(
        &db,
        &ZeroOrAiMockAnalyzer,
        &ReGenreScope::TrackIds(vec![borderline_id]),
        true,
        false,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(targeted_ai.analyzed_count, 1);

    let targeted_regene = run_regene_analysis(
        &MockAnalyzer,
        &db,
        &GenreEngine::new(&default_genre_aliases()),
        ReGenreScope::TrackIds(vec![borderline_id]),
        0.30,
        true,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(targeted_regene.analyzed_count, 1);

    // Scan remaining tracks (incremental skips borderline, scans suno + clean_zero)
    let rest_ai = run_ai_detection_scan(
        &db,
        &ZeroOrAiMockAnalyzer,
        &ReGenreScope::AllLibrary,
        false,
        false,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(rest_ai.analyzed_count, 2);

    // clean_zero (0.0) must be hidden from list_ai_detections, counts, and badge map
    let visible = db.list_ai_detections(None, "").unwrap();
    assert_eq!(visible.len(), 2);
    assert!(visible.iter().all(|r| r.ai_probability >= 0.0005));
    let counts = db.ai_detection_counts().unwrap();
    assert_eq!(counts.total, 2);
    assert_eq!(counts.likely_ai, 1);
    assert_eq!(counts.uncertain, 1);
    assert_eq!(counts.likely_human, 0);
    assert_eq!(db.ai_verdict_map().unwrap().len(), 2);

    // Ignoring suno_id clears LikelyAi, removes it from visible AI Detector & badge map,
    // and keeps it skipped on incremental rescan.
    let updated = db.ignore_ai_detections(&[suno_id]).unwrap();
    assert_eq!(updated, 1);

    let visible_after = db.list_ai_detections(None, "").unwrap();
    assert_eq!(visible_after.len(), 1);
    assert_eq!(visible_after[0].track_id, borderline_id);
    let counts_after = db.ai_detection_counts().unwrap();
    assert_eq!(counts_after.total, 1);
    assert_eq!(counts_after.likely_ai, 0);
    assert!(!db.ai_verdict_map().unwrap().contains_key(&suno_id));

    let incremental = run_ai_detection_scan(
        &db,
        &ZeroOrAiMockAnalyzer,
        &ReGenreScope::AllLibrary,
        false,
        false,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(incremental.analyzed_count, 0);
}

fn write_tone_wav(path: &Path, freq_hz: f32, amp: f32, secs: f32, genre: &str) {
    let sample_rate: u32 = 44_100;
    let total_samples = (sample_rate as f32 * secs) as usize;
    let mut pcm = Vec::with_capacity(total_samples * 2);
    for i in 0..total_samples {
        let t = i as f32 / sample_rate as f32;
        let sample = ((2.0 * std::f32::consts::PI * freq_hz * t).sin() * amp * 32_767.0)
            .clamp(-32_767.0, 32_767.0) as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }

    let channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
    let block_align = channels * (bits_per_sample / 8);

    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    let riff_size = 4 + (8 + 16) + (8 + pcm.len() as u32);
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(&pcm);
    fs::write(path, &wav).unwrap();

    let mut tag = Tag::new(TagType::RiffInfo);
    tag.set_genre(genre.to_string());
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

#[test]
fn sonic_map_db_persistence_incremental_skip_and_cascade_delete() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_tone_wav(&watch.join("sub_bass.wav"), 55.0, 0.70, 2.0, "Techno");
    write_tone_wav(&watch.join("mid_groove.wav"), 440.0, 0.45, 2.0, "House");
    write_tone_wav(&watch.join("airy_chime.wav"), 8_800.0, 0.30, 2.0, "Ambient");

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let aliases = default_genre_aliases();
    let cancel_arc = std::sync::Arc::new(AtomicBool::new(false));

    let first = run_sonic_map_build(
        &db,
        false,
        false,
        false,
        &aliases,
        &cancel_arc,
        |_| {},
    )
    .unwrap();
    assert_eq!(first.total_candidates, 3);
    assert_eq!(first.analyzed, 3);
    assert_eq!(first.failed, 0);
    assert_eq!(first.layout_points, 3);

    assert_eq!(db.count_sonic_map_coverage(false).unwrap(), (3, 3));
    let pts = db.list_sonic_map_points(false).unwrap();
    assert_eq!(pts.len(), 3);
    let bass_pt = pts.iter().find(|p| p.file_name == "sub_bass.wav").unwrap();
    let airy_pt = pts.iter().find(|p| p.file_name == "airy_chime.wav").unwrap();
    assert!(bass_pt.features.sub_bass > airy_pt.features.sub_bass);
    assert!(airy_pt.features.air_shimmer > bass_pt.features.air_shimmer);

    // Incremental build skips already-cached tracks
    let second = run_sonic_map_build(
        &db,
        false,
        false,
        false,
        &aliases,
        &cancel_arc,
        |_| {},
    )
    .unwrap();
    assert_eq!(second.analyzed, 0);
    assert_eq!(second.skipped_cached, 3);

    // Deleting a track cascades into track_sonic_features
    let mid_id = pts
        .iter()
        .find(|p| p.file_name == "mid_groove.wav")
        .unwrap()
        .track_id;
    let del_res = delete_tracks(&db, &[mid_id], true);
    assert_eq!(del_res.len(), 1);
    assert!(del_res[0].success);
    assert_eq!(db.count_sonic_map_coverage(false).unwrap(), (2, 2));
    assert_eq!(db.list_sonic_map_points(false).unwrap().len(), 2);
}

#[test]
fn append_tracks_to_playlist_preserves_order_and_deduplicates() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(&watch.join("t1.mp3"), Some("House"), None, Some("T1"), 0xC1);
    write_synthetic_mp3(&watch.join("t2.mp3"), Some("House"), None, Some("T2"), 0xC2);
    write_synthetic_mp3(&watch.join("t3.mp3"), Some("Techno"), None, Some("T3"), 0xC3);

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let all = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    let id1 = all.iter().find(|t| t.file_name == "t1.mp3").unwrap().id;
    let id2 = all.iter().find(|t| t.file_name == "t2.mp3").unwrap().id;
    let id3 = all.iter().find(|t| t.file_name == "t3.mp3").unwrap().id;

    let pl_id = db.create_playlist("Peak Hour", &[id1]).unwrap();
    let (added, skipped) = db
        .append_tracks_to_playlist(pl_id, &[id1, id3, id2, id3])
        .unwrap();
    assert_eq!(added, 2);
    assert_eq!(skipped, 2);

    let tracks = db.get_playlist_tracks(pl_id).unwrap();
    assert_eq!(
        tracks.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![id1, id3, id2]
    );
    let summaries = db.list_playlists().unwrap();
    assert_eq!(summaries[0].track_count, 3);
}

#[test]
fn beatport_parenthetical_slash_and_genre_similarity_classification() {
    // 1. Even with zero user aliases, '/' inside parentheses is never chopped into separate tokens
    let bare_engine = GenreEngine::new(&std::collections::BTreeMap::new());
    assert_eq!(
        bare_engine
            .resolve_tag_genre("Techno (Raw . Deep / Hypnotic")
            .as_deref(),
        Some("Techno (Raw . Deep - Hypnotic")
    );
    assert_eq!(
        bare_engine
            .resolve_tag_genre("Techno (Raw / Deep / Hypnotic)")
            .as_deref(),
        Some("Techno (Raw - Deep - Hypnotic)")
    );

    // 2. Default aliases canonicalize Beatport's raw/deep/hypnotic & minimal/deep tech forms cleanly
    let default_engine = GenreEngine::new(&default_genre_aliases());
    assert_eq!(
        default_engine
            .resolve_tag_genre("Techno (Raw / Deep / Hypnotic)")
            .as_deref(),
        Some("Techno (Raw Deep Hypnotic)")
    );
    assert_eq!(
        default_engine
            .resolve_tag_genre("Techno (Raw . Deep / Hypnotic")
            .as_deref(),
        Some("Techno (Raw Deep Hypnotic)")
    );
    assert_eq!(
        default_engine
            .resolve_tag_genre("Minimal / Deep Tech")
            .as_deref(),
        Some("Minimal Deep Tech")
    );

    // 3. Similarity classifier separates twins & fuzzy matches from genuinely distinct DJ genres
    assert!(matches!(
        classify_genre_similarity("Techno (Raw . Deep / Hypnotic", "Techno (Raw Deep Hypnotic"),
        Some((GenreSimilarityKind::PunctuationTwin, _))
    ));
    assert!(matches!(
        classify_genre_similarity("Minimal / Deep Tech", "Minimal Deep Tech"),
        Some((GenreSimilarityKind::PunctuationTwin, _))
    ));
    assert!(matches!(
        classify_genre_similarity("Tech House", "TechHouse"),
        Some((GenreSimilarityKind::PunctuationTwin, _))
    ));
    assert!(matches!(
        classify_genre_similarity("Deep Tech", "Minimal Deep Tech"),
        Some((GenreSimilarityKind::FuzzyMatch, _))
    ));
    assert!(matches!(
        classify_genre_similarity("Techno (Raw Deep Hypn", "Techno (Raw Deep Hypnotic)"),
        Some((GenreSimilarityKind::FuzzyMatch, _))
    ));

    // Must NOT falsely pair distinct electronic subgenres
    assert_eq!(classify_genre_similarity("House", "Deep House"), None);
    assert_eq!(classify_genre_similarity("Deep House", "Tech House"), None);
    assert_eq!(classify_genre_similarity("Techno", "Melodic Techno"), None);

    // 4. Import-time matching respects all 3 policies and Keep Separate ignore list
    let existing = vec![
        "Techno (Raw Deep Hypnotic)".to_string(),
        "Minimal Deep Tech".to_string(),
    ];
    assert_eq!(
        match_existing_genre_on_import(
            "Techno (Raw . Deep / Hypnotic",
            &existing,
            DuplicateGenreImportPolicy::AutoMergeTwinsQueueFuzzy,
            &[],
        ),
        ImportGenreMatch::AutoMergedTwin {
            target: "Techno (Raw Deep Hypnotic)".to_string(),
        }
    );
    assert_eq!(
        match_existing_genre_on_import(
            "Techno (Raw . Deep / Hypnotic",
            &existing,
            DuplicateGenreImportPolicy::AlwaysQueueForReview,
            &[],
        ),
        ImportGenreMatch::KeepIncoming {
            similar_existing: Some((
                "Techno (Raw Deep Hypnotic)".to_string(),
                GenreSimilarityKind::PunctuationTwin,
            )),
        }
    );
    assert_eq!(
        match_existing_genre_on_import(
            "Techno (Raw . Deep / Hypnotic",
            &existing,
            DuplicateGenreImportPolicy::Off,
            &[],
        ),
        ImportGenreMatch::KeepIncoming {
            similar_existing: None,
        }
    );

    let mut cfg = AppConfig::default();
    assert!(cfg.ignore_similar_genre_pair("Deep Tech", "Minimal Deep Tech"));
    assert_eq!(
        match_existing_genre_on_import(
            "Deep Tech",
            &existing,
            DuplicateGenreImportPolicy::AutoMergeTwinsQueueFuzzy,
            &cfg.ignored_similar_genre_pairs,
        ),
        ImportGenreMatch::KeepIncoming {
            similar_existing: None,
        }
    );
    let pairs = find_similar_genre_pairs(
        &[
            GenreCount {
                genre: "Deep Tech".to_string(),
                count: 2,
            },
            GenreCount {
                genre: "Minimal Deep Tech".to_string(),
                count: 10,
            },
        ],
        &cfg.ignored_similar_genre_pairs,
    );
    assert!(pairs.is_empty());
}

#[test]
fn merge_genre_folder_moves_tracks_removes_junk_only_dirs_and_respects_write_tags() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    // Seed Organizer folders directly inside MUSIC\ via rescan
    let src_dir = out.join("MUSIC").join("Techno (Raw . Deep - Hypnotic");
    let dst_dir = out.join("MUSIC").join("Techno (Raw Deep Hypnotic)");
    let other_src_dir = out.join("MUSIC").join("Deep-Step");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();
    fs::create_dir_all(&other_src_dir).unwrap();

    let moved_mp3 = src_dir.join("hypnotic_cut.mp3");
    write_synthetic_mp3(
        &moved_mp3,
        Some("Techno (Raw . Deep / Hypnotic"),
        Some("Artist"),
        Some("Hypnotic Cut"),
        0xD1,
    );
    // Simulate Windows Explorer Thumbs.db sitting inside the source folder
    fs::write(src_dir.join("Thumbs.db"), b"thumbcache").unwrap();

    write_synthetic_mp3(
        &dst_dir.join("existing_cut.mp3"),
        Some("Techno (Raw Deep Hypnotic)"),
        Some("Artist"),
        Some("Existing"),
        0xD2,
    );

    // Second source has a real non-audio cover.jpg, so folder should remain after moving tracks
    let kept_mp3 = other_src_dir.join("wobble.mp3");
    write_synthetic_mp3(&kept_mp3, Some("Deep-Step"), Some("Artist"), Some("Wobble"), 0xD3);
    fs::write(other_src_dir.join("cover.jpg"), b"jpegbytes").unwrap();

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let genre_engine = GenreEngine::new(&cfg.genre_aliases);
    rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();

    // 1. Merge with write_tags = true -> moves track, updates tag, removes Thumbs.db-only empty dir
    let summary = merge_genre_folder(
        &db,
        Some(&out),
        "Techno (Raw . Deep - Hypnotic",
        "Techno (Raw Deep Hypnotic)",
        LibraryMode::Organizer,
        true,
    )
    .unwrap();
    assert_eq!(summary.tracks_moved, 1);
    assert_eq!(summary.tracks_failed, 0);
    assert!(summary.empty_folder_removed);
    assert!(!src_dir.exists());

    let new_moved_path = dst_dir.join("hypnotic_cut.mp3");
    assert!(new_moved_path.is_file());
    let tagged = Probe::open(&new_moved_path).unwrap().read().unwrap();
    let tag_genre = tagged.primary_tag().and_then(|t| t.genre()).map(|c| c.to_string());
    assert_eq!(tag_genre.as_deref(), Some("Techno (Raw Deep Hypnotic)"));

    // 2. Merge with write_tags = false -> moves track + updates DB, preserves original tag & keeps cover.jpg dir
    let summary2 = merge_genre_folder(
        &db,
        Some(&out),
        "Deep-Step",
        "Dubstep",
        LibraryMode::Organizer,
        false,
    )
    .unwrap();
    assert_eq!(summary2.tracks_moved, 1);
    assert_eq!(summary2.tracks_failed, 0);
    assert!(!summary2.empty_folder_removed);
    assert!(other_src_dir.join("cover.jpg").is_file());

    let moved_dub_path = out.join("MUSIC").join("Dubstep").join("wobble.mp3");
    assert!(moved_dub_path.is_file());
    let tagged2 = Probe::open(&moved_dub_path).unwrap().read().unwrap();
    let tag_genre2 = tagged2.primary_tag().and_then(|t| t.genre()).map(|c| c.to_string());
    assert_eq!(tag_genre2.as_deref(), Some("Deep-Step"));
}

#[test]
fn import_pass_auto_merges_punctuation_twins_without_creating_duplicate_folder() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    let existing_dir = out.join("MUSIC").join("Techno (Raw Deep Hypnotic)");
    fs::create_dir_all(&existing_dir).unwrap();

    write_synthetic_mp3(
        &existing_dir.join("seed_track.mp3"),
        Some("Techno (Raw Deep Hypnotic)"),
        Some("DJ"),
        Some("Seed"),
        0xE1,
    );

    // Clear aliases so genre resolution produces the unmerged punctuation variant;
    // the import similarity guard should automatically route it into the existing twin folder!
    let mut cfg = AppConfig {
        watch_dir: Some(watch.clone()),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        duplicate_genre_import_policy: DuplicateGenreImportPolicy::AutoMergeTwinsQueueFuzzy,
        ..Default::default()
    };
    cfg.genre_aliases.clear();

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let genre_engine = GenreEngine::new(&cfg.genre_aliases);
    rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();

    write_synthetic_mp3(
        &watch.join("incoming_twin.mp3"),
        Some("Techno (Raw . Deep - Hypnotic"),
        Some("DJ"),
        Some("Incoming Twin"),
        0xE2,
    );

    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    let pass = run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();
    assert_eq!(pass.sorted_count, 1);

    assert!(existing_dir.join("incoming_twin.mp3").is_file());
    assert!(!out.join("MUSIC").join("Techno (Raw . Deep - Hypnotic").exists());

    let counts = db.genre_counts_filtered(false).unwrap();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].genre, "Techno (Raw Deep Hypnotic)");
    assert_eq!(counts[0].count, 2);
}

#[test]
fn instant_regene_assign_writes_metadata_moves_file_and_marks_proposal_applied() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(
        &watch.join("quick_pill.mp3"),
        Some("House"),
        Some("Pill DJ"),
        Some("Instant Move"),
        0xF1,
    );

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let tracks = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(tracks.len(), 1);
    let track_id = tracks[0].id;

    let proposal = ReGenreProposal {
        track_id,
        current_genre: "House".to_string(),
        proposed_genre: "Tech House".to_string(),
        confidence: 0.72,
        runner_ups: Vec::new(),
        analyzer_model: "EffNet".to_string(),
        decision: ReGenreDecision::Pending,
    };
    db.upsert_regene_proposal(&proposal).unwrap();
    assert_eq!(db.regene_counts().unwrap().pending, 1);

    let results = reassign_tracks_genre(&db, &out, &[track_id], "Melodic Techno");
    assert_eq!(results.len(), 1);
    assert!(results[0].success);
    assert_eq!(
        db.mark_regene_proposal_applied_for_track(track_id, "Melodic Techno")
            .unwrap(),
        1
    );

    let dest = out
        .join("MUSIC")
        .join("Melodic Techno")
        .join("quick_pill.mp3");
    assert!(dest.is_file());
    assert!(!out.join("MUSIC").join("House").join("quick_pill.mp3").exists());

    let tagged = Probe::open(&dest).unwrap().read().unwrap();
    let tag_genre = tagged.primary_tag().and_then(|t| t.genre()).map(|g| g.to_string());
    assert_eq!(tag_genre.as_deref(), Some("Melodic Techno"));

    let counts = db.regene_counts().unwrap();
    assert_eq!(counts.pending, 0);
    assert_eq!(counts.applied, 1);
    let applied_rows = db.list_regene_proposals(Some("Applied")).unwrap();
    assert_eq!(applied_rows.len(), 1);
    assert_eq!(applied_rows[0].proposed_genre, "Melodic Techno");
}

#[test]
fn undo_redo_end_to_end_covers_reclassify_tags_regene_ai_and_recycle_bin() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(
        &watch.join("undo_track.mp3"),
        Some("House"),
        Some("Original Artist"),
        Some("Original Title"),
        0xE1,
    );

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let track_before_reclass = db
        .list_tracks(TrackFilter::All, "", None, 50)
        .unwrap()
        .pop()
        .unwrap();
    let track_id = track_before_reclass.id;
    let house_path = out.join("MUSIC").join("House").join("undo_track.mp3");
    let techno_path = out.join("MUSIC").join("Techno").join("undo_track.mp3");
    assert!(house_path.is_file());

    let mut stack = UndoRedoStack::default();

    // 1. Genre reassign (House -> Techno)
    let reclass_res = reassign_track_genre(&db, &out, track_id, "Techno");
    assert!(reclass_res.is_ok(), "reassign failed: {reclass_res:?}");
    assert!(techno_path.is_file());
    assert!(!house_path.exists());
    let track_after_reclass = db.get_track_by_id(track_id).unwrap().unwrap();

    let reclass_entry = UndoEntry::new(
        "Reclassify House -> Techno",
        vec![UndoOp::TrackStateChange {
            before: Box::new(track_before_reclass.clone()),
            after: Box::new(track_after_reclass.clone()),
            tag_scope: TagRestoreScope::GenreOnly,
            regene_before: None,
            regene_after: None,
        }],
    );
    stack.push(reclass_entry);

    let undo_reclass = stack.pop_undo().unwrap();
    let (applied, failed, errs) = apply_undo_entry(
        &db,
        Some(&out),
        LibraryMode::Organizer,
        &undo_reclass,
        false,
    );
    assert_eq!((applied, failed), (1, 0), "errors: {errs:?}");
    assert!(house_path.is_file());
    assert!(!out.join("MUSIC").join("Techno").exists());
    let tagged = Probe::open(&house_path).unwrap().read().unwrap();
    let tag_genre = tagged.primary_tag().and_then(|t| t.genre()).map(|g| g.to_string());
    assert_eq!(tag_genre.as_deref(), Some("House"));
    assert_eq!(
        db.get_track_by_id(track_id).unwrap().unwrap().genre,
        "House"
    );
    stack.push_redo(undo_reclass);

    let redo_reclass = stack.pop_redo().unwrap();
    let (applied, failed, errs) = apply_undo_entry(
        &db,
        Some(&out),
        LibraryMode::Organizer,
        &redo_reclass,
        true,
    );
    assert_eq!((applied, failed), (1, 0), "errors: {errs:?}");
    assert!(techno_path.is_file());
    assert!(!house_path.exists());
    let tagged = Probe::open(&techno_path).unwrap().read().unwrap();
    let tag_genre = tagged.primary_tag().and_then(|t| t.genre()).map(|g| g.to_string());
    assert_eq!(tag_genre.as_deref(), Some("Techno"));

    // Undo back to House for next steps
    let (applied, failed, _) = apply_undo_entry(
        &db,
        Some(&out),
        LibraryMode::Organizer,
        &redo_reclass,
        false,
    );
    assert_eq!((applied, failed), (1, 0));
    assert!(house_path.is_file());

    // 2. Instant Re-genre Assign (Pending -> Applied) + undo/redo proposal transition
    let pid = db
        .upsert_regene_proposal(&ReGenreProposal {
            track_id,
            current_genre: "House".to_string(),
            proposed_genre: "Tech House".to_string(),
            confidence: 0.81,
            runner_ups: Vec::new(),
            analyzer_model: "EffNet".to_string(),
            decision: ReGenreDecision::Pending,
        })
        .unwrap();
    let regene_before_snap = db.get_regene_proposal_snapshot_by_id(pid).unwrap().unwrap();
    let track_before_instant = db.get_track_by_id(track_id).unwrap().unwrap();

    let inst_res = reassign_tracks_genre(&db, &out, &[track_id], "Melodic Techno");
    assert_eq!(inst_res.len(), 1);
    assert!(inst_res[0].success);
    assert_eq!(
        db.mark_regene_proposal_applied_for_track(track_id, "Melodic Techno")
            .unwrap(),
        1
    );
    let track_after_instant = db.get_track_by_id(track_id).unwrap().unwrap();
    let regene_after_snap = db.get_regene_proposal_snapshot_by_id(pid).unwrap().unwrap();

    let instant_entry = UndoEntry::new(
        "Quick-Assign Melodic Techno",
        vec![UndoOp::TrackStateChange {
            before: Box::new(track_before_instant),
            after: Box::new(track_after_instant),
            tag_scope: TagRestoreScope::GenreOnly,
            regene_before: Some((
                pid,
                regene_before_snap.decision.clone(),
                regene_before_snap.proposed_genre.clone(),
            )),
            regene_after: Some((
                pid,
                regene_after_snap.decision.clone(),
                regene_after_snap.proposed_genre.clone(),
            )),
        }],
    );
    let (applied, failed, errs) = apply_undo_entry(
        &db,
        Some(&out),
        LibraryMode::Organizer,
        &instant_entry,
        false,
    );
    assert_eq!((applied, failed), (1, 0), "errors: {errs:?}");
    assert!(house_path.is_file());
    let restored_prop = db.get_regene_proposal_snapshot_by_id(pid).unwrap().unwrap();
    assert_eq!(restored_prop.decision, ReGenreDecision::Pending);
    assert_eq!(restored_prop.proposed_genre, "Tech House");

    let (applied, failed, errs) = apply_undo_entry(
        &db,
        Some(&out),
        LibraryMode::Organizer,
        &instant_entry,
        true,
    );
    assert_eq!((applied, failed), (1, 0), "errors: {errs:?}");
    let reapplied_prop = db.get_regene_proposal_snapshot_by_id(pid).unwrap().unwrap();
    assert_eq!(reapplied_prop.decision, ReGenreDecision::Applied);
    assert_eq!(reapplied_prop.proposed_genre, "Melodic Techno");

    // 3. Re-genre decision (Pending -> Overridden("Minimal"))
    let dec_entry = UndoEntry::new(
        "Override Minimal",
        vec![UndoOp::ReGenreDecisionChange {
            changes: vec![(
                pid,
                ReGenreDecision::Pending,
                ReGenreDecision::Overridden("Minimal".to_string()),
            )],
        }],
    );
    db.set_regene_decision(pid, &ReGenreDecision::Overridden("Minimal".to_string()))
        .unwrap();
    let (applied, failed, _) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &dec_entry, false);
    assert_eq!((applied, failed), (1, 0));
    assert_eq!(
        db.get_regene_proposal_snapshot_by_id(pid).unwrap().unwrap().decision,
        ReGenreDecision::Pending
    );
    let (applied, failed, _) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &dec_entry, true);
    assert_eq!((applied, failed), (1, 0));
    assert_eq!(
        db.get_regene_proposal_snapshot_by_id(pid).unwrap().unwrap().decision,
        ReGenreDecision::Overridden("Minimal".to_string())
    );

    // 4. Multi-field edit_tracks_tags (Artist/Title/Comment/Genre)
    let track_before_tag = db.get_track_by_id(track_id).unwrap().unwrap();
    let patch = TagEditPatch {
        genre: TagFieldEdit::Set("Deep House".to_string()),
        artist: TagFieldEdit::Set("Edited Artist".to_string()),
        title: TagFieldEdit::Set("Edited Title".to_string()),
        comment: TagFieldEdit::Set("Peak Time".to_string()),
        ..Default::default()
    };
    let tag_res = edit_tracks_tags(&db, &[track_id], &patch);
    assert_eq!(tag_res.len(), 1);
    assert!(tag_res[0].success);
    let track_after_tag = db.get_track_by_id(track_id).unwrap().unwrap();
    assert_eq!(track_after_tag.artist.as_deref(), Some("Edited Artist"));
    assert_eq!(track_after_tag.title.as_deref(), Some("Edited Title"));
    assert_eq!(track_after_tag.comment.as_deref(), Some("Peak Time"));

    let tag_entry = UndoEntry::new(
        "Edit Tags",
        vec![UndoOp::TrackStateChange {
            before: Box::new(track_before_tag.clone()),
            after: Box::new(track_after_tag.clone()),
            tag_scope: TagRestoreScope::AllFields,
            regene_before: None,
            regene_after: None,
        }],
    );
    let (applied, failed, errs) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &tag_entry, false);
    assert_eq!((applied, failed), (1, 0), "errors: {errs:?}");
    let track_after_tag_undo = db.get_track_by_id(track_id).unwrap().unwrap();
    assert_eq!(track_after_tag_undo.artist.as_deref(), Some("Original Artist"));
    assert_eq!(track_after_tag_undo.title.as_deref(), Some("Original Title"));
    assert!(track_after_tag_undo.comment.is_none());
    let disk_path = Path::new(&track_after_tag_undo.file_path);
    let tagged = Probe::open(disk_path).unwrap().read().unwrap();
    let primary = tagged.primary_tag().unwrap();
    assert_eq!(primary.artist().as_deref(), Some("Original Artist"));
    assert_eq!(primary.title().as_deref(), Some("Original Title"));

    let (applied, failed, errs) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &tag_entry, true);
    assert_eq!((applied, failed), (1, 0), "errors: {errs:?}");
    let track_after_tag_redo = db.get_track_by_id(track_id).unwrap().unwrap();
    assert_eq!(track_after_tag_redo.artist.as_deref(), Some("Edited Artist"));
    assert_eq!(track_after_tag_redo.title.as_deref(), Some("Edited Title"));
    assert_eq!(track_after_tag_redo.comment.as_deref(), Some("Peak Time"));

    // 5. ignore_ai_detections Undo / Redo
    db.upsert_ai_detection(
        track_id,
        &AiTrackAnalysis {
            ai_probability: 0.92,
            peak_freqs_hz: vec![12000.0],
            max_residue_db: -42.0,
            duration_secs: 180.0,
            tag_hint: Some("suno".to_string()),
            evidence: "synthetic peak".to_string(),
        },
        AiVerdict::LikelyAi,
        "FakeprintTest",
    )
    .unwrap();
    let ai_before = db.get_ai_detection_snapshot_for_track(track_id).unwrap().unwrap();
    assert_eq!(db.ignore_ai_detections(&[track_id]).unwrap(), 1);
    let ai_after = db.get_ai_detection_snapshot_for_track(track_id).unwrap().unwrap();
    assert_eq!(ai_after.verdict, AiVerdict::LikelyHuman);
    assert_eq!(ai_after.ai_probability, 0.0);

    let ai_entry = UndoEntry::new(
        "Ignore AI Detection",
        vec![UndoOp::AiIgnoreChange {
            before: vec![ai_before.clone()],
            after: vec![ai_after.clone()],
        }],
    );
    let (applied, failed, _) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &ai_entry, false);
    assert_eq!((applied, failed), (1, 0));
    let ai_undone = db.get_ai_detection_snapshot_for_track(track_id).unwrap().unwrap();
    assert_eq!(ai_undone.verdict, AiVerdict::LikelyAi);
    assert!((ai_undone.ai_probability - 0.92).abs() < 1e-4);

    let (applied, failed, _) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &ai_entry, true);
    assert_eq!((applied, failed), (1, 0));
    let ai_redone = db.get_ai_detection_snapshot_for_track(track_id).unwrap().unwrap();
    assert_eq!(ai_redone.verdict, AiVerdict::LikelyHuman);
    assert_eq!(ai_redone.ai_probability, 0.0);

    // 6. UndoRedoStack branching clears redo_stack on new push
    let mut branch_stack = UndoRedoStack::default();
    branch_stack.push(dec_entry.clone());
    branch_stack.push(ai_entry.clone());
    let popped = branch_stack.pop_undo().unwrap();
    branch_stack.push_redo(popped);
    assert_eq!(branch_stack.snapshot().redo_stack.len(), 1);
    branch_stack.push(tag_entry);
    assert!(branch_stack.snapshot().redo_stack.is_empty());

    // 7. Recycle Bin Delete Undo / Redo (with proposal, AI detection, and playlist membership)
    let pl_id = db.create_playlist("Warmup Set", &[track_id]).unwrap();
    let del_snap = DeletedTrackSnapshot {
        track: db.get_track_by_id(track_id).unwrap().unwrap(),
        regene_proposal: db.get_regene_proposal_snapshot_for_track(track_id).unwrap(),
        ai_detection: db.get_ai_detection_snapshot_for_track(track_id).unwrap(),
        playlist_memberships: db.list_playlist_memberships_for_track(track_id).unwrap(),
    };
    let track_disk_path = Path::new(&del_snap.track.file_path).to_path_buf();
    assert_eq!(del_snap.playlist_memberships.len(), 1);
    assert_eq!(del_snap.playlist_memberships[0].0, pl_id);

    let del_res = delete_tracks(&db, &[track_id], false);
    assert_eq!(del_res.len(), 1);
    assert!(del_res[0].success, "recycle delete failed: {:?}", del_res[0].error);
    assert!(!track_disk_path.exists());
    assert!(db.get_track_by_id(track_id).unwrap().is_none());

    let del_entry = UndoEntry::new(
        "Move to Recycle Bin",
        vec![UndoOp::RecycleBinDelete {
            deleted: vec![del_snap],
        }],
    );
    let (applied, failed, errs) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &del_entry, false);
    assert_eq!((applied, failed), (1, 0), "recycle undo errors: {errs:?}");
    assert!(track_disk_path.is_file());
    assert!(db.get_track_by_id(track_id).unwrap().is_some());
    assert!(db.get_regene_proposal_snapshot_for_track(track_id).unwrap().is_some());
    assert!(db.get_ai_detection_snapshot_for_track(track_id).unwrap().is_some());
    assert_eq!(
        db.list_playlist_memberships_for_track(track_id).unwrap().len(),
        1
    );

    let (applied, failed, errs) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &del_entry, true);
    assert_eq!((applied, failed), (1, 0), "recycle redo errors: {errs:?}");
    assert!(!track_disk_path.exists());
    assert!(db.get_track_by_id(track_id).unwrap().is_none());

    // Restore once more so the temp file is cleaned up by TempDir rather than left in the user's Recycle Bin
    let (applied, failed, errs) =
        apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &del_entry, false);
    assert_eq!((applied, failed), (1, 0), "recycle final cleanup errors: {errs:?}");
    assert!(track_disk_path.is_file());
}

#[test]
fn regene_all_library_tracks_lists_analyzed_and_unanalyzed_with_genre_filter_and_hide_loops() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(&watch.join("a_house.mp3"), Some("House"), Some("DJ A"), Some("House Groove"), 0xA1);
    write_synthetic_mp3(&watch.join("b_techno.mp3"), Some("Techno"), Some("DJ B"), Some("Techno Cut"), 0xA2);
    write_synthetic_mp3(&watch.join("c_loop.mp3"), Some("Loops"), Some("Sample"), Some("Drum Loop"), 0xA3);

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let all_tracks = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    let house_id = all_tracks.iter().find(|t| t.genre == "House").unwrap().id;
    let techno_id = all_tracks.iter().find(|t| t.genre == "Techno").unwrap().id;

    db.upsert_regene_proposal(&ReGenreProposal {
        track_id: house_id,
        current_genre: "House".to_string(),
        proposed_genre: "Tech House".to_string(),
        confidence: 0.84,
        runner_ups: Vec::new(),
        analyzer_model: "EffNet".to_string(),
        decision: ReGenreDecision::Pending,
    })
    .unwrap();

    let counts_no_loops = db.regene_counts_filtered(true).unwrap();
    assert_eq!(counts_no_loops.pending, 1);
    assert_eq!(counts_no_loops.total_library_tracks, 2);

    let counts_with_loops = db.regene_counts_filtered(false).unwrap();
    assert_eq!(counts_with_loops.total_library_tracks, 3);

    let rows_all = db.list_all_tracks_with_regene(true, None).unwrap();
    assert_eq!(rows_all.len(), 2);
    assert_eq!(rows_all[0].track_id, house_id);
    assert!(rows_all[0].has_proposal);
    assert_eq!(rows_all[0].proposed_genre, "Tech House");
    assert_eq!(rows_all[1].track_id, techno_id);
    assert!(!rows_all[1].has_proposal);
    assert_eq!(rows_all[1].id, 0);
    assert_eq!(rows_all[1].current_genre, "Techno");

    let techno_only = db.list_all_tracks_with_regene(true, Some("Techno")).unwrap();
    assert_eq!(techno_only.len(), 1);
    assert_eq!(techno_only[0].track_id, techno_id);

    // Quick-assigning an unanalyzed track updates live current_genre in All Library Tracks mode
    let res = reassign_tracks_genre(&db, &out, &[techno_id], "Deep House");
    assert_eq!(res.len(), 1);
    assert!(res[0].success);
    assert!(db
        .list_all_tracks_with_regene(true, Some("Techno"))
        .unwrap()
        .is_empty());
    let deep_house = db.list_all_tracks_with_regene(true, Some("Deep House")).unwrap();
    assert_eq!(deep_house.len(), 1);
    assert_eq!(deep_house[0].track_id, techno_id);
    assert!(!deep_house[0].has_proposal);
}

#[test]
fn apply_approved_regene_reports_progress_and_supports_cancel() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(&watch.join("prog_one.mp3"), Some("House"), Some("A1"), Some("T1"), 0xB1);
    write_synthetic_mp3(&watch.join("prog_two.mp3"), Some("House"), Some("A2"), Some("T2"), 0xB2);
    write_synthetic_mp3(&watch.join("prog_three.mp3"), Some("House"), Some("A3"), Some("T3"), 0xB3);

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let tracks = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(tracks.len(), 3);
    for (idx, t) in tracks.iter().enumerate() {
        db.upsert_regene_proposal(&ReGenreProposal {
            track_id: t.id,
            current_genre: "House".to_string(),
            proposed_genre: "Techno".to_string(),
            confidence: 0.90 - (idx as f32) * 0.05,
            runner_ups: Vec::new(),
            analyzer_model: "EffNet".to_string(),
            decision: ReGenreDecision::Approved,
        })
        .unwrap();
    }

    // Cancel after processing the first item
    let cancel_apply = AtomicBool::new(false);
    let mut events: Vec<(u64, u64, String)> = Vec::new();
    let cancelled_res = apply_approved_regene_proposals_with_progress(
        &db,
        Some(&out),
        true,
        Some(&cancel_apply),
        |completed, total, item| {
            events.push((completed, total, item.to_string()));
            if completed == 1 {
                cancel_apply.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    )
    .unwrap();
    assert_eq!(cancelled_res.len(), 1);
    assert!(cancelled_res[0].success);
    assert_eq!(events.first().map(|e| (e.0, e.1)), Some((0, 3)));
    assert!(events.iter().any(|e| e.0 == 1 && e.1 == 3 && !e.2.is_empty()));

    // Apply remaining 2 approved tracks cleanly without cancellation
    let mut events_rest: Vec<(u64, u64, String)> = Vec::new();
    let rest_res = apply_approved_regene_proposals_with_progress(
        &db,
        Some(&out),
        true,
        None,
        |completed, total, item| {
            events_rest.push((completed, total, item.to_string()));
        },
    )
    .unwrap();
    assert_eq!(rest_res.len(), 2);
    assert!(rest_res.iter().all(|r| r.success));
    assert_eq!(events_rest.first().map(|e| (e.0, e.1)), Some((0, 2)));
    assert_eq!(events_rest.last().map(|e| (e.0, e.1)), Some((2, 2)));
    assert_eq!(db.regene_counts().unwrap().approved, 0);
    assert_eq!(db.regene_counts().unwrap().applied, 3);
}

fn write_melodic_wav(
    path: &Path,
    genre: Option<&str>,
    artist: Option<&str>,
    title: Option<&str>,
    freq_hz: f32,
    duration_secs: f32,
) {
    let sample_rate: u32 = 22_050;
    let total_samples = (sample_rate as f32 * duration_secs) as usize;
    let mut pcm: Vec<u8> = Vec::with_capacity(total_samples * 2);
    for i in 0..total_samples {
        let t = i as f32 / sample_rate as f32;
        let mod_f = freq_hz * (1.0 + 0.15 * (t * 0.7).sin());
        let val = 0.45 * (2.0 * std::f32::consts::PI * mod_f * t).sin()
            + 0.25 * (2.0 * std::f32::consts::PI * (mod_f * 1.5) * t).sin()
            + 0.15 * (2.0 * std::f32::consts::PI * (mod_f * 2.2) * t).cos();
        let s16 = (val.clamp(-0.95, 0.95) * i16::MAX as f32) as i16;
        pcm.extend_from_slice(&s16.to_le_bytes());
    }

    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    let riff_size = 4 + (8 + 16) + (8 + pcm.len() as u32);
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(&pcm);
    fs::write(path, &wav).unwrap();

    if genre.is_some() || artist.is_some() || title.is_some() {
        let mut tag = Tag::new(TagType::RiffInfo);
        if let Some(g) = genre {
            tag.set_genre(g.to_string());
        }
        if let Some(a) = artist {
            tag.set_artist(a.to_string());
        }
        if let Some(ti) = title {
            tag.set_title(ti.to_string());
        }
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }
}

#[test]
fn retagged_track_still_caught_by_audio_fingerprint_dedupe() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    let src1 = watch.join("Artist - Deep Pulse.wav");
    write_melodic_wav(&src1, Some("House"), Some("Artist"), Some("Deep Pulse"), 180.0, 18.0);

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let cfg = AppConfig {
        watch_dir: Some(watch.clone()),
        output_dir: Some(out.clone()),
        dedupe_mode: DedupeMode::ExactAndAudioFingerprint,
        stability_delay_secs: 0,
        ..Default::default()
    };

    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let first_tracks = db.list_tracks(TrackFilter::Sorted, "", None, 50).unwrap();
    assert_eq!(first_tracks.len(), 1);
    assert!(first_tracks[0].audio_fp.is_some());
    let orig_size = first_tracks[0].file_size;

    // Simulate user editing embedded tags (which changes byte size and BLAKE3 hash)
    let patch = TagEditPatch {
        genre: TagFieldEdit::Keep,
        artist: TagFieldEdit::Set("Artist Rewritten".to_string()),
        title: TagFieldEdit::Keep,
        album: TagFieldEdit::Keep,
        bpm: TagFieldEdit::Keep,
        musical_key: TagFieldEdit::Keep,
        comment: TagFieldEdit::Set("Extended Re-tag Note for Size Diff".to_string()),
    };
    let edit_res = edit_tracks_tags(&db, &[first_tracks[0].id], &patch);
    assert!(edit_res[0].success);

    // Import an unmodified download of the identical audio under a new filename
    let src2 = watch.join("Artist - Deep Pulse (Second Download).wav");
    write_melodic_wav(&src2, Some("House"), Some("Artist"), Some("Deep Pulse"), 180.0, 18.0);
    assert_eq!(fs::metadata(&src2).unwrap().len(), orig_size);

    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let dupes = db.list_tracks(TrackFilter::Dupe, "", None, 50).unwrap();
    assert_eq!(dupes.len(), 1, "expected re-tagged track to catch fresh download via audio_fp");
    assert!(dupes[0].duplicate_of_path.is_some());
    assert!(dupes[0]
        .dupe_reason
        .as_deref()
        .is_some_and(|r| r.contains("Identical Audio")));
}

#[test]
fn library_duplicate_scanner_surfaces_cross_folder_pairs_swap_with_playlists_and_ignore() {
    let tmp = TempDir::new().unwrap();
    let out = tmp.path().join("out");
    let house_dir = out.join("MUSIC").join("House");
    let techno_dir = out.join("MUSIC").join("Techno");
    fs::create_dir_all(&house_dir).unwrap();
    fs::create_dir_all(&techno_dir).unwrap();

    let copy1 = house_dir.join("Track A.wav");
    let copy2 = techno_dir.join("Track A (Retagged).wav");
    write_melodic_wav(&copy1, Some("House"), Some("DJ A"), Some("Neon"), 240.0, 18.0);
    write_melodic_wav(
        &copy2,
        Some("Techno"),
        Some("DJ A"),
        Some("Neon Different Metadata"),
        240.0,
        18.0,
    );

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let cfg = AppConfig {
        output_dir: Some(out.clone()),
        library_mode: LibraryMode::Organizer,
        dedupe_mode: DedupeMode::ExactAndAudioFingerprint,
        ..Default::default()
    };
    let genre_engine = GenreEngine::new(&default_genre_aliases());
    rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();

    let all = db.list_tracks(TrackFilter::All, "", None, 50).unwrap();
    assert_eq!(all.len(), 2);
    let copy1_rec = all.iter().find(|t| t.file_name == "Track A.wav").unwrap().clone();
    let copy2_rec = all
        .iter()
        .find(|t| t.file_name == "Track A (Retagged).wav")
        .unwrap()
        .clone();

    // Put copy2 into a playlist before swapping
    let pl_id = db.create_playlist("Peak Set", &[copy2_rec.id]).unwrap();

    let report = scan_library_duplicates(&db, &cfg, true, |_, _, _| {}).unwrap();
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].match_kind, DuplicateMatchKind::AudioFingerprint);
    assert_eq!(report.groups[0].members.len(), 2);

    // Swap keeping copy1 and moving copy2 to DUPES\ (playlist membership must transfer to copy1!)
    swap_duplicate_track(
        &db,
        Some(&out),
        LibraryMode::Organizer,
        copy1_rec.id,
        copy2_rec.id,
        false,
        false,
    )
    .unwrap();

    let pl_tracks = db.get_playlist_tracks(pl_id).unwrap();
    assert_eq!(pl_tracks.len(), 1);
    assert_eq!(pl_tracks[0].id, copy1_rec.id);

    let after_swap_report = scan_library_duplicates(&db, &cfg, false, |_, _, _| {}).unwrap();
    assert_eq!(after_swap_report.groups.len(), 1);
    assert!(after_swap_report.groups[0].is_quarantined_dupe);

    // Marking "Not a Dupe" suppresses the pair from future scans
    db.ignore_duplicate_pair(copy1_rec.id, copy2_rec.id).unwrap();
    let after_ignore = scan_library_duplicates(&db, &cfg, false, |_, _, _| {}).unwrap();
    assert!(after_ignore.groups.is_empty());
}

#[test]
fn mix_variant_guard_separates_radio_vs_extended_but_pairs_copy_suffixes() {
    let tmp = TempDir::new().unwrap();
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let cfg = AppConfig {
        dedupe_protect_mix_variants: true,
        ..Default::default()
    };

    let make_track = |name: &str, title: &str, dur: f64| muz_core::db::NewTrack {
        file_path: tmp.path().join(name).to_string_lossy().to_string(),
        original_path: tmp.path().join(name).to_string_lossy().to_string(),
        source_zip: None,
        file_name: name.to_string(),
        extension: "mp3".to_string(),
        file_size: 4_000_000,
        blake3_hash: None,
        genre: "House".to_string(),
        genre_source: "ID3 Tag".to_string(),
        raw_tag_genre: Some("House".to_string()),
        artist: Some("Groove Syndicate".to_string()),
        title: Some(title.to_string()),
        album: None,
        bpm: Some(126.0),
        duration_secs: Some(dur),
        comment: None,
        musical_key: None,
        file_mtime: None,
        bitrate_kbps: Some(320),
        sample_rate_hz: Some(44_100),
        audio_fp: None,
        status: muz_core::db::TrackStatus::Sorted,
        duplicate_of_path: None,
        dupe_reason: None,
        batch_id: "t1".to_string(),
    };

    db.insert_track(&make_track("radio.mp3", "Solar Flare (Radio Edit)", 210.0))
        .unwrap();
    db.insert_track(&make_track("extended.mp3", "Solar Flare (Extended Mix)", 210.0))
        .unwrap();

    db.insert_track(&make_track("night_orig.mp3", "Night Drive (Original Mix)", 360.0))
        .unwrap();
    db.insert_track(&make_track("night_copy.mp3", "Night Drive (1)", 361.0))
        .unwrap();

    let report = scan_library_duplicates(&db, &cfg, false, |_, _, _| {}).unwrap();
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].match_kind, DuplicateMatchKind::MetadataDuration);
    let names: Vec<&str> = report.groups[0]
        .members
        .iter()
        .map(|m| m.track.file_name.as_str())
        .collect();
    assert!(names.contains(&"night_orig.mp3"));
    assert!(names.contains(&"night_copy.mp3"));
}

#[test]
fn track_can_still_be_moved_to_loops_when_hide_loops_is_enabled() {
    let tmp = TempDir::new().unwrap();
    let out = tmp.path().join("out");
    let house_dir = out.join("MUSIC").join("House");
    fs::create_dir_all(&house_dir).unwrap();
    let wav_path = house_dir.join("drum_loop_124.wav");
    write_synthetic_wav(&wav_path, Some("House"), 42);

    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let genre_engine = GenreEngine::new(&default_genre_aliases());
    rescan_library_database(&db, Some(&out), &genre_engine, false).unwrap();

    let visible_before = db
        .list_tracks_filtered(TrackFilter::All, "", None, true, 50)
        .unwrap();
    assert_eq!(visible_before.len(), 1);

    let res = reassign_tracks_genre_with_mode(
        &db,
        Some(&out),
        &[visible_before[0].id],
        "LOOPS",
        LibraryMode::Organizer,
    );
    assert!(res[0].success);
    assert!(out.join("LOOPS").join("drum_loop_124.wav").is_file());
    assert!(!wav_path.exists());

    let visible_after_hidden = db
        .list_tracks_filtered(TrackFilter::All, "", None, true, 50)
        .unwrap();
    assert!(visible_after_hidden.is_empty());

    let visible_after_shown = db
        .list_tracks_filtered(TrackFilter::All, "", None, false, 50)
        .unwrap();
    assert_eq!(visible_after_shown.len(), 1);
    assert_eq!(visible_after_shown[0].genre, "LOOPS");
}

#[test]
fn mix_guard_separates_original_vs_vocal_with_trailing_label_and_blocks_cross_artist_title_match() {
    let tmp = TempDir::new().unwrap();
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let cfg = AppConfig {
        dedupe_protect_mix_variants: true,
        dedupe_mode: DedupeMode::ExactAndAudioFingerprint,
        ..Default::default()
    };

    let make_row = |name: &str, artist: Option<&str>, title: Option<&str>, dur: f64, fp: Option<&str>| {
        muz_core::db::NewTrack {
            file_path: tmp.path().join(name).to_string_lossy().to_string(),
            original_path: tmp.path().join(name).to_string_lossy().to_string(),
            source_zip: None,
            file_name: name.to_string(),
            extension: "mp3".to_string(),
            file_size: 8_000_000,
            blake3_hash: None,
            genre: "Tech House".to_string(),
            genre_source: "ID3 Tag".to_string(),
            raw_tag_genre: Some("Tech House".to_string()),
            artist: artist.map(ToString::to_string),
            title: title.map(ToString::to_string),
            album: None,
            bpm: Some(128.0),
            duration_secs: Some(dur),
            comment: None,
            musical_key: None,
            file_mtime: None,
            bitrate_kbps: Some(320),
            sample_rate_hz: Some(44_100),
            audio_fp: fp.map(ToString::to_string),
            status: muz_core::db::TrackStatus::Sorted,
            duplicate_of_path: None,
            dupe_reason: None,
            batch_id: "t1".to_string(),
        }
    };

    // 1. Original Mix vs Vocal Mix with trailing release label [Brick Frequency], even if sharing an audio fp
    let shared_afp3 = "afp3:55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa";
    db.insert_track(&make_row(
        "Jam collective - My Boots (Original Mix) [Brick Frequency].mp3",
        Some("Jam Collective"),
        Some("My Boots (Original Mix) [Brick Frequency]"),
        270.0,
        Some(shared_afp3),
    ))
    .unwrap();
    db.insert_track(&make_row(
        "Jam collective - My Boots (Vocal Mix) [Brick Frequency].mp3",
        Some("Jam Collective"),
        Some("My Boots (Vocal Mix) [Brick Frequency]"),
        270.0,
        Some(shared_afp3),
    ))
    .unwrap();

    // 2. Different artists / Unknown Artist sharing the same track name
    db.insert_track(&make_row(
        "Dreams.mp3",
        Some("Unknown Artist"),
        Some("Dreams"),
        240.0,
        None,
    ))
    .unwrap();
    db.insert_track(&make_row(
        "Artist Beta - Dreams.mp3",
        Some("Artist Beta"),
        Some("Dreams"),
        240.0,
        None,
    ))
    .unwrap();
    db.insert_track(&make_row(
        "Artist Gamma - Dreams.mp3",
        Some("Artist Gamma"),
        Some("Dreams"),
        240.0,
        None,
    ))
    .unwrap();
    db.insert_track(&make_row(
        "Dreams Untagged.mp3",
        None,
        Some("Dreams"),
        240.0,
        None,
    ))
    .unwrap();

    // 3. Legacy polluted afp1 strings must be ignored cleanly
    db.insert_track(&make_row(
        "Willow Mosc - Dance Trip.mp3",
        Some("Willow Mosc"),
        Some("Dance Trip"),
        276.0,
        Some("afp1:0000000000000000000000000000000000000000000000000000000000000000"),
    ))
    .unwrap();
    db.insert_track(&make_row(
        "Blindada - London to Ibiza.mp3",
        Some("Blindada"),
        Some("London to Ibiza"),
        276.0,
        Some("afp1:0000000000000000000000000000000000000000000000000000000000000000"),
    ))
    .unwrap();

    let report = scan_library_duplicates(&db, &cfg, false, |_, _, _| {}).unwrap();
    assert!(
        report.groups.is_empty(),
        "expected 0 false groups, got: {:?}",
        report.groups.iter().map(|g| &g.reason).collect::<Vec<_>>()
    );
}

#[test]
fn ignore_duplicate_group_dismisses_all_pairwise_edges_of_cluster_permanently() {
    let tmp = TempDir::new().unwrap();
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let cfg = AppConfig::default();

    let mut ids = Vec::new();
    for i in 0..4 {
        let id = db
            .insert_track(&muz_core::db::NewTrack {
                file_path: tmp.path().join(format!("copy_{i}.mp3")).to_string_lossy().to_string(),
                original_path: tmp.path().join(format!("copy_{i}.mp3")).to_string_lossy().to_string(),
                source_zip: None,
                file_name: format!("copy_{i}.mp3"),
                extension: "mp3".to_string(),
                file_size: 5_000_000,
                blake3_hash: None,
                genre: "House".to_string(),
                genre_source: "ID3 Tag".to_string(),
                raw_tag_genre: Some("House".to_string()),
                artist: Some("Cluster Artist".to_string()),
                title: Some("Cluster Track".to_string()),
                album: None,
                bpm: Some(125.0),
                duration_secs: Some(300.0),
                comment: None,
                musical_key: None,
                file_mtime: None,
                bitrate_kbps: Some(320),
                sample_rate_hz: Some(44_100),
                audio_fp: Some("afp3:55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa".to_string()),
                status: muz_core::db::TrackStatus::Sorted,
                duplicate_of_path: None,
                dupe_reason: None,
                batch_id: "b1".to_string(),
            })
            .unwrap();
        ids.push(id);
    }

    let before = scan_library_duplicates(&db, &cfg, false, |_, _, _| {}).unwrap();
    assert_eq!(before.groups.len(), 1);
    assert_eq!(before.groups[0].members.len(), 4);

    // Dismissing the whole group in 1 call must eliminate every pairwise edge immediately
    db.ignore_duplicate_group(&ids).unwrap();
    let after = scan_library_duplicates(&db, &cfg, false, |_, _, _| {}).unwrap();
    assert!(
        after.groups.is_empty(),
        "expected cluster to disappear completely after ignore_duplicate_group"
    );
}

#[test]
fn low_entropy_repetitive_audio_is_rejected_by_afp2_entropy_guard() {
    let tmp = TempDir::new().unwrap();
    let flat_wav = tmp.path().join("flat_tone.wav");
    // Unmodulated steady tone has constant inter-band ratios across frames -> near-zero differential bits
    let sample_rate: u32 = 22_050;
    let total_samples = (sample_rate as usize) * 20;
    let mut pcm: Vec<u8> = Vec::with_capacity(total_samples * 2);
    for i in 0..total_samples {
        let t = i as f32 / sample_rate as f32;
        let val = 0.5 * (2.0 * std::f32::consts::PI * 220.0 * t).sin();
        let s16 = (val * i16::MAX as f32) as i16;
        pcm.extend_from_slice(&s16.to_le_bytes());
    }
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    let riff_size = 4 + (8 + 16) + (8 + pcm.len() as u32);
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(&pcm);
    fs::write(&flat_wav, &wav).unwrap();

    let fp_res = muz_core::compute_audio_fingerprint(&flat_wav);
    assert!(
        fp_res.is_err(),
        "expected constant/low-entropy waveform to be rejected instead of generating a colliding fingerprint, got {fp_res:?}"
    );
}

#[test]
fn robust_name_checking_blocks_unrelated_titles_and_hidden_loops_but_keeps_true_dupes() {
    let tmp = TempDir::new().unwrap();
    let db = CatalogDb::open(&tmp.path().join("catalog.db")).unwrap();
    let cfg = AppConfig {
        hide_loops_in_library: true,
        dedupe_require_name_match: true,
        dedupe_protect_mix_variants: true,
        ..Default::default()
    };

    let shared_afp3 = "afp3:55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa55aa";
    let make_row = |path: &str, name: &str, genre: &str, artist: &str, title: &str, dur: f64| {
        muz_core::db::NewTrack {
            file_path: path.to_string(),
            original_path: path.to_string(),
            source_zip: None,
            file_name: name.to_string(),
            extension: "mp3".to_string(),
            file_size: 14_000_000,
            blake3_hash: None,
            genre: genre.to_string(),
            genre_source: "ID3 Tag".to_string(),
            raw_tag_genre: Some(genre.to_string()),
            artist: Some(artist.to_string()),
            title: Some(title.to_string()),
            album: None,
            bpm: Some(128.0),
            duration_secs: Some(dur),
            comment: None,
            musical_key: None,
            file_mtime: None,
            bitrate_kbps: Some(320),
            sample_rate_hz: Some(44_100),
            audio_fp: Some(shared_afp3.to_string()),
            status: muz_core::db::TrackStatus::Sorted,
            duplicate_of_path: None,
            dupe_reason: None,
            batch_id: "b1".to_string(),
        }
    };

    // Hidden LOOPS should be excluded when hide_loops_in_library is true
    db.insert_track(&make_row(
        "D:\\Out\\LOOPS\\128_Echoes_Full_a.wav",
        "128_Echoes_Full_a.wav",
        "LOOPS",
        "",
        "128_Echoes_Full_a",
        8.0,
    ))
    .unwrap();
    db.insert_track(&make_row(
        "D:\\Out\\LOOPS\\128_Echoes_Full_b.wav",
        "128_Echoes_Full_b.wav",
        "LOOPS",
        "",
        "128_Echoes_Full_b",
        8.0,
    ))
    .unwrap();

    // Completely unrelated songs sharing ~6:00 length must NOT pair even if audio_fp collides
    db.insert_track(&make_row(
        "D:\\Out\\MUSIC\\Tech House\\Angel Heredia - Onit (Original Mix) [La Pera].mp3",
        "Angel Heredia - Onit (Original Mix) [La Pera].mp3",
        "Tech House",
        "Angel Heredia",
        "Onit (Original Mix)",
        360.0,
    ))
    .unwrap();
    db.insert_track(&make_row(
        "D:\\Out\\MUSIC\\Techno\\Nicolas Barnes - First Winter Night (Original Mix).mp3",
        "Nicolas Barnes - First Winter Night (Original Mix).mp3",
        "Techno",
        "Nicolas Barnes",
        "First Winter Night (Original Mix)",
        358.0,
    ))
    .unwrap();

    // Same artist, completely different titles must NOT pair
    db.insert_track(&make_row(
        "D:\\Out\\MUSIC\\House\\BWHYLE - Threshold (Radio Edit).mp3",
        "BWHYLE - Threshold (Radio Edit).mp3",
        "House",
        "BWHYLE",
        "Threshold (Radio Edit)",
        200.0,
    ))
    .unwrap();
    db.insert_track(&make_row(
        "D:\\Out\\MUSIC\\Tech House\\BWHYLE - Torsion (Radio Edit).mp3",
        "BWHYLE - Torsion (Radio Edit).mp3",
        "Tech House",
        "BWHYLE",
        "Torsion (Radio Edit)",
        200.0,
    ))
    .unwrap();

    // Genuine duplicate with label & track number variations SHOULD still match!
    db.insert_track(&make_row(
        "D:\\Out\\MUSIC\\House\\Taranco - Hold Me (Original Mix) [Manifest].mp3",
        "Taranco - Hold Me (Original Mix) [Manifest].mp3",
        "House",
        "Taranco",
        "Hold Me (Original Mix)",
        360.0,
    ))
    .unwrap();
    db.insert_track(&make_row(
        "D:\\Out\\MUSIC\\Tech House\\01 - Taranco feat. Guest - Hold Me.mp3",
        "01 - Taranco feat. Guest - Hold Me.mp3",
        "Tech House",
        "Taranco feat. Guest",
        "Hold Me",
        361.0,
    ))
    .unwrap();

    let report = scan_library_duplicates(&db, &cfg, false, |_, _, _| {}).unwrap();
    assert_eq!(report.groups.len(), 1);
    let names: Vec<&str> = report.groups[0]
        .members
        .iter()
        .map(|m| m.track.file_name.as_str())
        .collect();
    assert!(names.contains(&"Taranco - Hold Me (Original Mix) [Manifest].mp3"));
    assert!(names.contains(&"01 - Taranco feat. Guest - Hold Me.mp3"));
}

#[test]
fn playlist_undo_redo_recovers_clear_delete_move_rename_color_and_order() {
    let tmp = TempDir::new().unwrap();
    let watch = tmp.path().join("watch");
    let out = tmp.path().join("out");
    fs::create_dir_all(&watch).unwrap();
    fs::create_dir_all(&out).unwrap();

    write_synthetic_mp3(&watch.join("a.mp3"), Some("House"), Some("A"), Some("Track A"), 0x11);
    write_synthetic_mp3(&watch.join("b.mp3"), Some("House"), Some("B"), Some("Track B"), 0x12);
    write_synthetic_mp3(&watch.join("c.mp3"), Some("Techno"), Some("C"), Some("Track C"), 0x13);

    let cfg = AppConfig {
        watch_dir: Some(watch),
        output_dir: Some(out.clone()),
        stability_delay_secs: 0,
        disclaimer_accepted_version: CURRENT_DISCLAIMER_VERSION,
        ..Default::default()
    };
    let db = CatalogDb::open(&tmp.path().join("lib.db")).unwrap();
    let mut stability = StabilityTracker::new();
    let cancel = AtomicBool::new(false);
    run_processing_pass(&cfg, &db, &mut stability, &cancel, Some(false), |_| {}).unwrap();

    let tracks = db.list_tracks(TrackFilter::All, "", None, 100).unwrap();
    let t1 = tracks.iter().find(|t| t.file_name == "a.mp3").unwrap().id;
    let t2 = tracks.iter().find(|t| t.file_name == "b.mp3").unwrap().id;
    let t3 = tracks.iter().find(|t| t.file_name == "c.mp3").unwrap().id;

    let p1 = db.create_playlist("Warmup", &[t1, t2]).unwrap();
    db.set_playlist_color(p1, Some("#FB7185")).unwrap();
    let p2 = db.create_playlist("Peak", &[t3]).unwrap();

    // 1. Clear playlist -> Undo restores tracks in exact order -> Redo clears again
    db.save_playlist_items(p1, &[]).unwrap();
    let clear_entry = UndoEntry::new(
        "Clear 2 track(s)",
        vec![UndoOp::PlaylistItemsChange {
            playlist_id: p1,
            before_track_ids: vec![t1, t2],
            after_track_ids: Vec::new(),
        }],
    );
    let (_, failed, _) = apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &clear_entry, false);
    assert_eq!(failed, 0);
    assert_eq!(
        db.get_playlist_tracks(p1).unwrap().iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![t1, t2]
    );
    let (_, failed, _) = apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &clear_entry, true);
    assert_eq!(failed, 0);
    assert!(db.get_playlist_tracks(p1).unwrap().is_empty());
    let (_, _, _) = apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &clear_entry, false);

    // 2. Delete playlist -> Undo recreates playlist with original ID, color, position & tracks
    let snap_p1 = db.get_playlist_snapshot(p1).unwrap().unwrap();
    db.delete_playlist(p1).unwrap();
    assert!(db.get_playlist_snapshot(p1).unwrap().is_none());
    let del_entry = UndoEntry::new(
        "Delete playlist Warmup",
        vec![UndoOp::PlaylistLifecycle {
            snapshot: snap_p1.clone(),
            existed_before: true,
        }],
    );
    let (_, failed, _) = apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &del_entry, false);
    assert_eq!(failed, 0);
    let restored = db.get_playlist_snapshot(p1).unwrap().expect("restored snapshot");
    assert_eq!(restored.name, "Warmup");
    assert_eq!(restored.color_hex.as_deref(), Some("#FB7185"));
    assert_eq!(restored.track_ids, vec![t1, t2]);

    // 3. Move track between playlists -> Undo restores source & removes from destination atomically
    db.append_tracks_to_playlist(p2, &[t2]).unwrap();
    db.save_playlist_items(p1, &[t1]).unwrap();
    let move_entry = UndoEntry::new(
        "Move track Warmup -> Peak",
        vec![
            UndoOp::PlaylistItemsChange {
                playlist_id: p2,
                before_track_ids: vec![t3],
                after_track_ids: vec![t3, t2],
            },
            UndoOp::PlaylistItemsChange {
                playlist_id: p1,
                before_track_ids: vec![t1, t2],
                after_track_ids: vec![t1],
            },
        ],
    );
    let (_, failed, _) = apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &move_entry, false);
    assert_eq!(failed, 0);
    assert_eq!(
        db.get_playlist_tracks(p1).unwrap().iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![t1, t2]
    );
    assert_eq!(
        db.get_playlist_tracks(p2).unwrap().iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![t3]
    );

    // 4. Rename + Color + Overview reorder Undo/Redo
    db.rename_playlist(p1, "Warmup Renamed").unwrap();
    db.set_playlist_color(p1, Some("#38BDF8")).unwrap();
    let meta_entry = UndoEntry::new(
        "Meta update",
        vec![UndoOp::PlaylistMetaChange {
            playlist_id: p1,
            before_name: "Warmup".to_string(),
            after_name: "Warmup Renamed".to_string(),
            before_color: Some("#FB7185".to_string()),
            after_color: Some("#38BDF8".to_string()),
        }],
    );
    let (_, failed, _) = apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &meta_entry, false);
    assert_eq!(failed, 0);
    let meta_back = db.get_playlist_snapshot(p1).unwrap().unwrap();
    assert_eq!(meta_back.name, "Warmup");
    assert_eq!(meta_back.color_hex.as_deref(), Some("#FB7185"));

    db.reorder_playlists(&[p1, p2]).unwrap();
    let order_entry = UndoEntry::new(
        "Reorder",
        vec![UndoOp::PlaylistOrderChange {
            before_ids: vec![p2, p1],
            after_ids: vec![p1, p2],
        }],
    );
    let (_, failed, _) = apply_undo_entry(&db, Some(&out), LibraryMode::Organizer, &order_entry, false);
    assert_eq!(failed, 0);
    let ids: Vec<i64> = db.list_playlists().unwrap().iter().map(|p| p.id).collect();
    assert_eq!(ids, vec![p2, p1]);
}
