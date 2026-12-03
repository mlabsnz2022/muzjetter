use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use lofty::config::WriteOptions;
use lofty::tag::{Accessor, Tag, TagExt, TagType};
use muz_core::config::default_genre_aliases;
use muz_core::db::ZipCleanupStatus;
use muz_core::stability::{FileStability, StabilityTracker};
use muz_core::{
    delete_pending_zips, delete_tracks, keep_pending_zips, reassign_track_genre,
    run_processing_pass, sanitize_windows_folder_name, undo_last_batch, AppConfig, CatalogDb,
    DedupeMode, GenreEngine, TrackFilter,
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
    assert!(output_dir.join("Drum & Bass").join("alpha.mp3").exists());
    assert!(output_dir.join("Deep House").join("beta.wav").exists());
    assert!(output_dir.join("Techno").join("gamma_techno.wav").exists());
    assert!(output_dir.join("UNKNOWN").join("mystery_track.mp3").exists());
    assert!(output_dir.join("DUPES").join("alpha_copy.mp3").exists());
    assert!(output_dir.join("Melodic Techno").join("pack_track.mp3").exists());
    assert!(output_dir.join("Trance").join("pack_loop [Trance].wav").exists());
    // ZIP2 fell back to ZIP name -> Dubstep!
    assert!(output_dir.join("Dubstep").join("untitled_banger.mp3").exists());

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
        fs::metadata(output_dir.join("Trance").join("pack_loop [Trance].wav"))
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
    fs::copy(output_dir.join("House").join("initial_loose.mp3"), &loose_a).unwrap();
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
    assert!(output_dir.join("Trance").join("brand_new.wav").exists());
    assert!(output_dir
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
