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
    delete_pending_zips, keep_pending_zips, reassign_track_genre, run_processing_pass,
    sanitize_windows_folder_name, undo_last_batch, AppConfig, CatalogDb, DedupeMode, GenreEngine,
    TrackFilter,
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
