use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::Utc;
use crate::ai_detect::{AiTrackAnalysis, AiVerdict};
use crate::history::{AiDetectionSnapshot, ProposalSnapshot};
use crate::regene::{GenrePrediction, ReGenreDecision, ReGenreProposal, ReGenreScope};
use crate::sonic_map::{SonicFeatures, SonicMapPoint};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub type MissingTrackTiming = (i64, String, Option<f64>, Option<f64>);
pub type TrackStampMap = HashMap<String, (i64, u64, Option<i64>)>;
pub type SonicStampMap = HashMap<i64, (Option<i64>, u32, bool)>;

const EXCLUDE_LOOPS_SQL: &str =
    " AND LOWER(genre) != 'loops' AND LOWER(REPLACE(file_path, '/', '\\')) NOT LIKE '%\\loops\\%'";

/// Minimum AI probability displayed as non-zero (`>= 0.05%` rounds to `>= 0.1%`).
/// Tracks below this threshold (including user-ignored rows) are hidden from the AI Detector view.
pub const AI_VISIBLE_MIN_PROBABILITY: f32 = 0.0005;

fn append_regene_scope_filter(
    sql: &mut String,
    bind_vals: &mut Vec<rusqlite::types::Value>,
    scope: &ReGenreScope,
) -> bool {
    match scope {
        ReGenreScope::AllLibrary => true,
        ReGenreScope::SortedOnly => {
            sql.push_str(" AND t.status = 'Sorted'");
            true
        }
        ReGenreScope::UnknownOnly => {
            sql.push_str(" AND t.status = 'Unknown'");
            true
        }
        ReGenreScope::Genre(g) => {
            sql.push_str(" AND t.genre = ?");
            bind_vals.push(rusqlite::types::Value::Text(g.clone()));
            true
        }
        ReGenreScope::TrackIds(ids) => {
            if ids.is_empty() {
                return false;
            }
            let placeholders = vec!["?"; ids.len()].join(", ");
            sql.push_str(&format!(" AND t.id IN ({placeholders})"));
            for &id in ids {
                bind_vals.push(rusqlite::types::Value::Integer(id));
            }
            true
        }
    }
}

/// Normalizes a filesystem path into a canonical lookup key for SQLite comparisons.
/// Strips Windows `\\?\` verbatim prefixes, normalizes separators, trims trailing
/// slashes (except drive roots like `d:\`), and lowercases on Windows.
pub fn normalize_db_path(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            if let Ok(canon_parent) = fs::canonicalize(parent) {
                return canon_parent.join(name);
            }
        }
        path.to_path_buf()
    });
    normalize_path_str(&resolved.to_string_lossy())
}

/// Normalizes a stored path string, canonicalizing it if the path currently exists on disk
/// so Windows 8.3 short paths (`MLABS-~1`) match canonical paths (`MLABS-AMD`).
fn normalize_stored_path(raw: &str) -> String {
    let p = Path::new(raw);
    if p.exists() {
        normalize_db_path(p)
    } else {
        normalize_path_str(raw)
    }
}

fn normalize_path_str(raw: &str) -> String {
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    #[cfg(windows)]
    let mut s = stripped.replace('/', "\\");
    #[cfg(not(windows))]
    let mut s = stripped.to_string();

    while s.len() > 1 && (s.ends_with('\\') || s.ends_with('/')) {
        // Preserve Windows drive root such as "C:\"
        #[cfg(windows)]
        if s.len() == 3 && s.as_bytes()[1] == b':' {
            break;
        }
        s.pop();
    }

    #[cfg(windows)]
    {
        s.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        s
    }
}

fn mtimes_match(stored: i64, current: i64) -> bool {
    (stored - current).abs() <= 2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackStatus {
    Sorted,
    Unknown,
    Dupe,
}

impl TrackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sorted => "Sorted",
            Self::Unknown => "Unknown",
            Self::Dupe => "Dupe",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "Sorted" => Self::Sorted,
            "Dupe" => Self::Dupe,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZipCleanupStatus {
    PendingConfirmation,
    DeletedRecycleBin,
    DeletedPermanent,
    Kept,
}

impl ZipCleanupStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PendingConfirmation => "PendingConfirmation",
            Self::DeletedRecycleBin => "DeletedRecycleBin",
            Self::DeletedPermanent => "DeletedPermanent",
            Self::Kept => "Kept",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "PendingConfirmation" => Self::PendingConfirmation,
            "DeletedRecycleBin" => Self::DeletedRecycleBin,
            "DeletedPermanent" => Self::DeletedPermanent,
            "Kept" => Self::Kept,
            _ => Self::PendingConfirmation,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackRecord {
    pub id: i64,
    pub file_path: String,
    pub original_path: String,
    pub source_zip: Option<String>,
    pub file_name: String,
    pub extension: String,
    pub file_size: u64,
    pub blake3_hash: Option<String>,
    pub genre: String,
    pub genre_source: String,
    pub raw_tag_genre: Option<String>,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub album: Option<String>,
    pub bpm: Option<f64>,
    pub duration_secs: Option<f64>,
    pub comment: Option<String>,
    pub musical_key: Option<String>,
    pub file_mtime: Option<i64>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub audio_fp: Option<String>,
    pub status: TrackStatus,
    pub duplicate_of_path: Option<String>,
    pub dupe_reason: Option<String>,
    pub processed_at: String,
    pub batch_id: String,
}

#[derive(Debug, Clone)]
pub struct NewTrack {
    pub file_path: String,
    pub original_path: String,
    pub source_zip: Option<String>,
    pub file_name: String,
    pub extension: String,
    pub file_size: u64,
    pub blake3_hash: Option<String>,
    pub genre: String,
    pub genre_source: String,
    pub raw_tag_genre: Option<String>,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub album: Option<String>,
    pub bpm: Option<f64>,
    pub duration_secs: Option<f64>,
    pub comment: Option<String>,
    pub musical_key: Option<String>,
    pub file_mtime: Option<i64>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub audio_fp: Option<String>,
    pub status: TrackStatus,
    pub duplicate_of_path: Option<String>,
    pub dupe_reason: Option<String>,
    pub batch_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingZipRecord {
    pub id: i64,
    pub zip_path: String,
    pub zip_size: u64,
    pub zip_mtime: i64,
    pub extracted_count: usize,
    pub verified_count: usize,
    pub non_audio_files: Vec<String>,
    pub extracted_destinations: Vec<String>,
    pub status: ZipCleanupStatus,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbiguousZipRecord {
    pub id: i64,
    pub zip_path: String,
    pub zip_size: u64,
    pub zip_mtime: i64,
    pub audio_count: usize,
    pub total_entries: usize,
    pub avg_duration_secs: Option<f64>,
    pub reason: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityRecord {
    pub id: i64,
    pub timestamp: String,
    pub level: String,
    pub action: String,
    pub message: String,
    pub source_path: Option<String>,
    pub dest_path: Option<String>,
    pub batch_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DashboardStats {
    pub total_tracks: usize,
    pub sorted_tracks: usize,
    pub unknown_tracks: usize,
    pub dupe_tracks: usize,
    pub distinct_genres: usize,
    pub pending_zips_count: usize,
    pub pending_zips_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DbRescanSummary {
    pub checked_tracks: usize,
    pub removed_tracks: usize,
    pub removed_pending_zips: usize,
    pub added_tracks: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenreCount {
    pub genre: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistSummary {
    pub id: i64,
    pub name: String,
    pub color_hex: Option<String>,
    pub track_count: usize,
    pub total_duration_secs: f64,
    pub total_bytes: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistSnapshot {
    pub id: i64,
    pub name: String,
    pub color_hex: Option<String>,
    pub position: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    pub track_ids: Vec<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReGenreCounts {
    pub pending: usize,
    pub approved: usize,
    pub kept: usize,
    pub applied: usize,
    pub matched: usize,
    pub total_library_tracks: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReGenreProposalRow {
    pub id: i64,
    pub track_id: i64,
    pub has_proposal: bool,
    pub file_path: String,
    pub file_name: String,
    pub extension: String,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub album: Option<String>,
    pub bpm: Option<f64>,
    pub duration_secs: Option<f64>,
    pub comment: Option<String>,
    pub musical_key: Option<String>,
    pub file_size: u64,
    pub genre_source: String,
    pub status: TrackStatus,
    pub processed_at: String,
    pub current_genre: String,
    pub proposed_genre: String,
    pub confidence: f32,
    pub runner_ups: Vec<GenrePrediction>,
    pub analyzer_model: String,
    pub decision: ReGenreDecision,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiDetectionCounts {
    pub total: usize,
    pub likely_ai: usize,
    pub uncertain: usize,
    pub likely_human: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiDetectionRow {
    pub id: i64,
    pub track_id: i64,
    pub file_path: String,
    pub file_name: String,
    pub extension: String,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub album: Option<String>,
    pub bpm: Option<f64>,
    pub duration_secs: Option<f64>,
    pub comment: Option<String>,
    pub musical_key: Option<String>,
    pub file_size: u64,
    pub genre: String,
    pub genre_source: String,
    pub status: TrackStatus,
    pub processed_at: String,
    pub ai_probability: f32,
    pub verdict: AiVerdict,
    pub evidence: String,
    pub tag_hint: Option<String>,
    pub analyzer_model: String,
    pub analyzed_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackFilter {
    #[default]
    All,
    Sorted,
    Unknown,
    Dupe,
}

/// Thread-safe SQLite catalog wrapper.
#[derive(Clone)]
pub struct CatalogDb {
    conn: Arc<Mutex<Connection>>,
}

impl CatalogDb {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create DB dir {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("Failed to open SQLite catalog at {}", path.display()))?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init_schema()?;
        Ok(db)
    }

    /// Hot-swaps the underlying SQLite database connection to `path`, creating schema if needed.
    pub fn switch_to_file(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create DB dir {}", parent.display()))?;
        }
        let new_conn = Connection::open(path)
            .with_context(|| format!("Failed to open SQLite catalog at {}", path.display()))?;
        {
            let mut guard = self.conn.lock().unwrap();
            *guard = new_conn;
        }
        self.init_schema()?;
        Ok(())
    }

    /// Empties all tables in the active SQLite database (used when resetting a library DB cleanly).
    pub fn clear_all_library_tables(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            DELETE FROM playlist_items;
            DELETE FROM playlists;
            DELETE FROM ai_detections;
            DELETE FROM track_sonic_features;
            DELETE FROM regene_proposals;
            DELETE FROM tracks;
            DELETE FROM pending_zips;
            DELETE FROM ambiguous_zips;
            DELETE FROM activity_log;
            DELETE FROM scanned_source_files;
            DELETE FROM scanned_zip_entries;
            "#,
        )?;
        Ok(())
    }

    /// Returns the number of tracks in another SQLite library file without disturbing the active DB.
    pub fn quick_track_count_for_db_file(path: &Path) -> Option<usize> {
        if !path.is_file() {
            return None;
        }
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .ok()?;
        Some(count.max(0) as usize)
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_path TEXT NOT NULL UNIQUE,
                original_path TEXT NOT NULL,
                source_zip TEXT,
                file_name TEXT NOT NULL,
                extension TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                blake3_hash TEXT,
                genre TEXT NOT NULL,
                genre_source TEXT NOT NULL,
                raw_tag_genre TEXT,
                artist TEXT,
                title TEXT,
                album TEXT,
                bpm REAL,
                duration_secs REAL,
                comment TEXT,
                musical_key TEXT,
                file_mtime INTEGER,
                bitrate_kbps INTEGER,
                sample_rate_hz INTEGER,
                audio_fp TEXT,
                status TEXT NOT NULL,
                duplicate_of_path TEXT,
                dupe_reason TEXT,
                processed_at TEXT NOT NULL,
                batch_id TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_tracks_size ON tracks(file_size);
            CREATE INDEX IF NOT EXISTS idx_tracks_hash ON tracks(blake3_hash);
            CREATE INDEX IF NOT EXISTS idx_tracks_status ON tracks(status);
            CREATE INDEX IF NOT EXISTS idx_tracks_genre ON tracks(genre);
            CREATE INDEX IF NOT EXISTS idx_tracks_batch ON tracks(batch_id);

            CREATE TABLE IF NOT EXISTS pending_zips (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                zip_path TEXT NOT NULL UNIQUE,
                zip_size INTEGER NOT NULL,
                zip_mtime INTEGER NOT NULL,
                extracted_count INTEGER NOT NULL,
                verified_count INTEGER NOT NULL,
                non_audio_files_json TEXT NOT NULL,
                extracted_destinations_json TEXT NOT NULL,
                status TEXT NOT NULL,
                created_at TEXT NOT NULL,
                resolved_at TEXT
            );

            CREATE TABLE IF NOT EXISTS ambiguous_zips (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                zip_path TEXT NOT NULL UNIQUE,
                zip_size INTEGER NOT NULL,
                zip_mtime INTEGER NOT NULL,
                audio_count INTEGER NOT NULL,
                total_entries INTEGER NOT NULL,
                avg_duration_secs REAL,
                reason TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS activity_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp TEXT NOT NULL,
                level TEXT NOT NULL,
                action TEXT NOT NULL,
                message TEXT NOT NULL,
                source_path TEXT,
                dest_path TEXT,
                batch_id TEXT
            );

            CREATE TABLE IF NOT EXISTS regene_proposals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                current_genre TEXT NOT NULL,
                proposed_genre TEXT NOT NULL,
                confidence REAL NOT NULL,
                runner_ups_json TEXT NOT NULL,
                analyzer_model TEXT NOT NULL,
                decision TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS scanned_source_files (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_root TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_kind TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                file_mtime INTEGER NOT NULL,
                status TEXT NOT NULL,
                note TEXT,
                scanned_at TEXT NOT NULL,
                UNIQUE(source_root, file_path)
            );

            CREATE INDEX IF NOT EXISTS idx_scanned_source_root_path
                ON scanned_source_files(source_root, file_path);
            CREATE INDEX IF NOT EXISTS idx_scanned_source_file_path
                ON scanned_source_files(file_path);

            CREATE TABLE IF NOT EXISTS scanned_zip_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_root TEXT NOT NULL,
                zip_path TEXT NOT NULL,
                entry_path TEXT NOT NULL,
                entry_size INTEGER NOT NULL,
                entry_crc32 INTEGER NOT NULL,
                dest_path TEXT,
                scanned_at TEXT NOT NULL,
                UNIQUE(source_root, zip_path, entry_path, entry_crc32)
            );

            CREATE INDEX IF NOT EXISTS idx_scanned_zip_entries_lookup
                ON scanned_zip_entries(source_root, zip_path);
            CREATE INDEX IF NOT EXISTS idx_regene_proposals_track
                ON regene_proposals(track_id);
            CREATE INDEX IF NOT EXISTS idx_regene_proposals_decision
                ON regene_proposals(decision);

            CREATE TABLE IF NOT EXISTS ai_detections (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL UNIQUE,
                ai_probability REAL NOT NULL,
                verdict TEXT NOT NULL,
                evidence TEXT NOT NULL,
                tag_hint TEXT,
                analyzer_model TEXT NOT NULL,
                analyzed_at TEXT NOT NULL,
                FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_ai_detections_verdict
                ON ai_detections(verdict);
            CREATE INDEX IF NOT EXISTS idx_ai_detections_prob
                ON ai_detections(ai_probability DESC);

            CREATE TABLE IF NOT EXISTS playlists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playlist_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                added_at TEXT NOT NULL,
                UNIQUE(playlist_id, track_id)
            );
            CREATE INDEX IF NOT EXISTS idx_playlist_items_playlist_pos
                ON playlist_items(playlist_id, position);

            CREATE TABLE IF NOT EXISTS track_sonic_features (
                track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                file_mtime INTEGER,
                analyzer_version INTEGER NOT NULL,
                used_neural_fusion INTEGER NOT NULL DEFAULT 0,
                features_json TEXT NOT NULL,
                galaxy_x REAL NOT NULL DEFAULT 0.0,
                galaxy_y REAL NOT NULL DEFAULT 0.0,
                analyzed_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS ignored_duplicate_pairs (
                track_id_a INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                track_id_b INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                created_at TEXT NOT NULL,
                PRIMARY KEY (track_id_a, track_id_b)
            );
            "#,
        )?;

        // Idempotent column migrations for existing databases
        let mut existing_cols = HashSet::new();
        {
            let mut stmt = conn.prepare("PRAGMA table_info(tracks)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for row in rows {
                existing_cols.insert(row?);
            }
        }
        for (col_name, col_type) in [
            ("comment", "TEXT"),
            ("musical_key", "TEXT"),
            ("file_mtime", "INTEGER"),
            ("bitrate_kbps", "INTEGER"),
            ("sample_rate_hz", "INTEGER"),
            ("audio_fp", "TEXT"),
            ("dupe_reason", "TEXT"),
        ] {
            if !existing_cols.contains(col_name) {
                conn.execute(
                    &format!("ALTER TABLE tracks ADD COLUMN {col_name} {col_type}"),
                    [],
                )?;
            }
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_tracks_audio_fp ON tracks(audio_fp)",
            [],
        )?;
        let mut playlist_cols = HashSet::new();
        {
            let mut stmt = conn.prepare("PRAGMA table_info(playlists)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for row in rows {
                playlist_cols.insert(row?);
            }
        }
        if !playlist_cols.contains("color_hex") {
            conn.execute("ALTER TABLE playlists ADD COLUMN color_hex TEXT", [])?;
        }
        if !playlist_cols.contains("position") {
            conn.execute("ALTER TABLE playlists ADD COLUMN position INTEGER", [])?;
        }
        // Backfill missing playlist positions once in current display order
        let has_null_pos: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlists WHERE position IS NULL)",
            [],
            |r| r.get(0),
        )?;
        if has_null_pos {
            let mut stmt = conn.prepare(
                "SELECT id FROM playlists ORDER BY COALESCE(position, 2147483647) ASC, updated_at DESC, LOWER(name) ASC",
            )?;
            let ordered: Vec<i64> = stmt
                .query_map([], |r| r.get::<_, i64>(0))?
                .filter_map(Result::ok)
                .collect();
            drop(stmt);
            for (pos, pid) in ordered.into_iter().enumerate() {
                conn.execute(
                    "UPDATE playlists SET position = ?1 WHERE id = ?2",
                    params![pos as i64, pid],
                )?;
            }
        }
        Ok(())
    }

    pub fn insert_track(&self, track: &NewTrack) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO tracks (
                file_path, original_path, source_zip, file_name, extension,
                file_size, blake3_hash, genre, genre_source, raw_tag_genre,
                artist, title, album, bpm, duration_secs,
                comment, musical_key, file_mtime,
                bitrate_kbps, sample_rate_hz, audio_fp,
                status, duplicate_of_path, dupe_reason, processed_at, batch_id
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10,
                ?11, ?12, ?13, ?14, ?15,
                ?16, ?17, ?18,
                ?19, ?20, ?21,
                ?22, ?23, ?24, ?25, ?26
            )
            ON CONFLICT(file_path) DO UPDATE SET
                file_size = excluded.file_size,
                blake3_hash = COALESCE(excluded.blake3_hash, tracks.blake3_hash),
                genre = excluded.genre,
                genre_source = excluded.genre_source,
                raw_tag_genre = excluded.raw_tag_genre,
                artist = excluded.artist,
                title = excluded.title,
                album = excluded.album,
                bpm = excluded.bpm,
                duration_secs = excluded.duration_secs,
                comment = excluded.comment,
                musical_key = excluded.musical_key,
                file_mtime = excluded.file_mtime,
                bitrate_kbps = COALESCE(excluded.bitrate_kbps, tracks.bitrate_kbps),
                sample_rate_hz = COALESCE(excluded.sample_rate_hz, tracks.sample_rate_hz),
                audio_fp = COALESCE(excluded.audio_fp, tracks.audio_fp),
                status = excluded.status,
                duplicate_of_path = excluded.duplicate_of_path,
                dupe_reason = COALESCE(excluded.dupe_reason, tracks.dupe_reason),
                processed_at = excluded.processed_at,
                batch_id = excluded.batch_id
            "#,
            params![
                track.file_path,
                track.original_path,
                track.source_zip,
                track.file_name,
                track.extension,
                track.file_size as i64,
                track.blake3_hash,
                track.genre,
                track.genre_source,
                track.raw_tag_genre,
                track.artist,
                track.title,
                track.album,
                track.bpm,
                track.duration_secs,
                track.comment,
                track.musical_key,
                track.file_mtime,
                track.bitrate_kbps.map(|v| v as i64),
                track.sample_rate_hz.map(|v| v as i64),
                track.audio_fp,
                track.status.as_str(),
                track.duplicate_of_path,
                track.dupe_reason,
                now,
                track.batch_id,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn track_exists_by_path(&self, file_path: &Path) -> Result<bool> {
        let key = file_path.to_string_lossy().to_string();
        let conn = self.conn.lock().unwrap();
        let exists: Option<i64> = conn
            .query_row(
                "SELECT id FROM tracks WHERE file_path = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Ok(true);
        }
        #[cfg(windows)]
        {
            let ci_exists: Option<i64> = conn
                .query_row(
                    "SELECT id FROM tracks WHERE file_path = ?1 COLLATE NOCASE",
                    params![key],
                    |r| r.get(0),
                )
                .optional()?;
            if ci_exists.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Returns candidate non-dupe tracks matching `file_size` for deduplication.
    pub fn find_tracks_by_size(&self, file_size: u64) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT * FROM tracks WHERE file_size = ?1 AND status != 'Dupe' ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![file_size as i64], row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn update_track_hash(&self, id: i64, blake3_hash: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE tracks SET blake3_hash = ?1 WHERE id = ?2",
            params![blake3_hash, id],
        )?;
        Ok(())
    }

    pub fn update_track_audio_fp(&self, id: i64, audio_fp: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE tracks SET audio_fp = ?1 WHERE id = ?2",
            params![audio_fp, id],
        )?;
        Ok(())
    }

    pub fn update_track_quality_meta(
        &self,
        id: i64,
        bitrate_kbps: Option<u32>,
        sample_rate_hz: Option<u32>,
        duration_secs: Option<f64>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            UPDATE tracks
            SET bitrate_kbps = COALESCE(?1, bitrate_kbps),
                sample_rate_hz = COALESCE(?2, sample_rate_hz),
                duration_secs = COALESCE(?3, duration_secs)
            WHERE id = ?4
            "#,
            params![
                bitrate_kbps.map(|v| v as i64),
                sample_rate_hz.map(|v| v as i64),
                duration_secs,
                id
            ],
        )?;
        Ok(())
    }

    pub fn find_tracks_by_audio_fp(&self, audio_fp: &str) -> Result<Vec<TrackRecord>> {
        if !audio_fp.starts_with("afp3:") {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT * FROM tracks WHERE audio_fp = ?1 AND status != 'Dupe' ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![audio_fp], row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_tracks_with_audio_fp(&self) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT * FROM tracks WHERE audio_fp LIKE 'afp3:%' AND status != 'Dupe' ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_all_tracks_for_dedupe(&self, hide_loops: bool) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from("SELECT * FROM tracks WHERE 1=1");
        if hide_loops {
            sql.push_str(EXCLUDE_LOOPS_SQL);
        }
        sql.push_str(" ORDER BY id ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_track_playlist_names(&self) -> Result<HashMap<i64, Vec<String>>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT pi.track_id, p.name
            FROM playlist_items pi
            JOIN playlists p ON p.id = pi.playlist_id
            ORDER BY p.name ASC
            "#,
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut map: HashMap<i64, Vec<String>> = HashMap::new();
        for row in rows {
            let (tid, name) = row?;
            let entry = map.entry(tid).or_default();
            if !entry.contains(&name) {
                entry.push(name);
            }
        }
        Ok(map)
    }

    pub fn ignore_duplicate_pair(&self, id_a: i64, id_b: i64) -> Result<()> {
        if id_a == id_b {
            return Ok(());
        }
        let (a, b) = if id_a < id_b { (id_a, id_b) } else { (id_b, id_a) };
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO ignored_duplicate_pairs (track_id_a, track_id_b, created_at) VALUES (?1, ?2, ?3)",
            params![a, b, now],
        )?;
        Ok(())
    }

    pub fn ignore_duplicate_group(&self, track_ids: &[i64]) -> Result<()> {
        if track_ids.len() < 2 {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for i in 0..track_ids.len() {
            for j in (i + 1)..track_ids.len() {
                let id_a = track_ids[i];
                let id_b = track_ids[j];
                if id_a == id_b {
                    continue;
                }
                let (a, b) = if id_a < id_b { (id_a, id_b) } else { (id_b, id_a) };
                tx.execute(
                    "INSERT OR IGNORE INTO ignored_duplicate_pairs (track_id_a, track_id_b, created_at) VALUES (?1, ?2, ?3)",
                    params![a, b, now],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_ignored_duplicate_pairs(&self) -> Result<HashSet<(i64, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT track_id_a, track_id_b FROM ignored_duplicate_pairs")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = HashSet::new();
        for row in rows {
            let (a, b) = row?;
            out.insert(if a < b { (a, b) } else { (b, a) });
        }
        Ok(out)
    }

    pub fn clear_ignored_duplicate_pairs(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let removed = conn.execute("DELETE FROM ignored_duplicate_pairs", [])?;
        Ok(removed)
    }

    pub fn transfer_playlist_memberships(&self, from_track_id: i64, to_track_id: i64) -> Result<usize> {
        if from_track_id == to_track_id {
            return Ok(0);
        }
        let conn = self.conn.lock().unwrap();
        let moved = conn.execute(
            r#"
            INSERT OR IGNORE INTO playlist_items (playlist_id, track_id, position, added_at)
            SELECT playlist_id, ?2, position, added_at
            FROM playlist_items
            WHERE track_id = ?1
            "#,
            params![from_track_id, to_track_id],
        )?;
        conn.execute(
            "DELETE FROM playlist_items WHERE track_id = ?1",
            params![from_track_id],
        )?;
        Ok(moved)
    }

    pub fn promote_dupe_track_record(
        &self,
        keep_id: i64,
        new_path: &Path,
        genre: &str,
        status: TrackStatus,
        genre_source: &str,
    ) -> Result<()> {
        let path_str = new_path.to_string_lossy().to_string();
        let file_name = new_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let file_mtime = file_mtime_epoch(new_path);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            UPDATE tracks
            SET file_path = ?1,
                file_name = ?2,
                genre = ?3,
                status = ?4,
                genre_source = ?5,
                file_mtime = COALESCE(?6, file_mtime),
                duplicate_of_path = NULL,
                dupe_reason = NULL
            WHERE id = ?7
            "#,
            params![
                path_str,
                file_name,
                genre,
                status.as_str(),
                genre_source,
                file_mtime,
                keep_id
            ],
        )?;
        Ok(())
    }

    pub fn demote_track_to_dupe(
        &self,
        track_id: i64,
        dupe_path: &Path,
        matched_original_path: &str,
        reason: &str,
    ) -> Result<()> {
        let path_str = dupe_path.to_string_lossy().to_string();
        let file_name = dupe_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let file_mtime = file_mtime_epoch(dupe_path);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            UPDATE tracks
            SET file_path = ?1,
                file_name = ?2,
                genre = 'DUPES',
                status = 'Dupe',
                file_mtime = COALESCE(?3, file_mtime),
                duplicate_of_path = ?4,
                dupe_reason = ?5
            WHERE id = ?6
            "#,
            params![path_str, file_name, file_mtime, matched_original_path, reason, track_id],
        )?;
        Ok(())
    }

    pub fn update_track_genre_and_path(
        &self,
        id: i64,
        new_path: &Path,
        new_genre: &str,
        new_status: TrackStatus,
        genre_source: &str,
    ) -> Result<()> {
        let path_str = new_path.to_string_lossy().to_string();
        let file_name = new_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE tracks SET file_path = ?1, file_name = ?2, genre = ?3, status = ?4, genre_source = ?5 WHERE id = ?6",
            params![path_str, file_name, new_genre, new_status.as_str(), genre_source, id],
        )?;
        Ok(())
    }

    pub fn get_track_by_id(&self, id: i64) -> Result<Option<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT * FROM tracks WHERE id = ?1", params![id], row_to_track)
            .optional()
            .map_err(Into::into)
    }

    pub fn delete_track_by_id(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM tracks WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn list_tracks(
        &self,
        filter: TrackFilter,
        search: &str,
        genre_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<TrackRecord>> {
        self.list_tracks_filtered(filter, search, genre_filter, false, limit)
    }

    pub fn list_tracks_filtered(
        &self,
        filter: TrackFilter,
        search: &str,
        genre_filter: Option<&str>,
        hide_loops: bool,
        limit: usize,
    ) -> Result<Vec<TrackRecord>> {
        let slice: Vec<String> = genre_filter
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default();
        self.list_tracks_filtered_multi(filter, search, &slice, false, hide_loops, limit)
    }

    pub fn list_tracks_filtered_multi(
        &self,
        filter: TrackFilter,
        search: &str,
        genre_filters: &[String],
        exclude_genres: bool,
        hide_loops: bool,
        limit: usize,
    ) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from("SELECT * FROM tracks WHERE 1=1");
        let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();

        match filter {
            TrackFilter::All => {}
            TrackFilter::Sorted => sql.push_str(" AND status = 'Sorted'"),
            TrackFilter::Unknown => sql.push_str(" AND status = 'Unknown'"),
            TrackFilter::Dupe => sql.push_str(" AND status = 'Dupe'"),
        }

        if hide_loops {
            sql.push_str(EXCLUDE_LOOPS_SQL);
        }

        let clean_genres: Vec<&str> = genre_filters
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        if !clean_genres.is_empty() {
            let placeholders = vec!["?"; clean_genres.len()].join(", ");
            if exclude_genres {
                sql.push_str(&format!(" AND genre NOT IN ({placeholders})"));
            } else {
                sql.push_str(&format!(" AND genre IN ({placeholders})"));
            }
            for g in clean_genres {
                bind_vals.push(rusqlite::types::Value::Text(g.to_string()));
            }
        }

        let trimmed_search = search.trim();
        if !trimmed_search.is_empty() {
            let pattern = format!("%{}%", trimmed_search.to_lowercase());
            sql.push_str(
                " AND (LOWER(file_name) LIKE ? OR LOWER(genre) LIKE ? OR LOWER(COALESCE(artist,'')) LIKE ? OR LOWER(COALESCE(title,'')) LIKE ? OR LOWER(COALESCE(comment,'')) LIKE ? OR LOWER(COALESCE(musical_key,'')) LIKE ? OR LOWER(file_path) LIKE ?)",
            );
            for _ in 0..7 {
                bind_vals.push(rusqlite::types::Value::Text(pattern.clone()));
            }
        }

        sql.push_str(" ORDER BY id DESC LIMIT ?");
        bind_vals.push(rusqlite::types::Value::Integer(limit as i64));

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn genre_counts(&self) -> Result<Vec<GenreCount>> {
        self.genre_counts_filtered(false)
    }

    pub fn genre_counts_filtered(&self, hide_loops: bool) -> Result<Vec<GenreCount>> {
        let conn = self.conn.lock().unwrap();
        let sql = if hide_loops {
            format!(
                "SELECT genre, COUNT(*) as cnt FROM tracks WHERE status = 'Sorted'{EXCLUDE_LOOPS_SQL} GROUP BY genre ORDER BY cnt DESC, genre ASC"
            )
        } else {
            "SELECT genre, COUNT(*) as cnt FROM tracks WHERE status = 'Sorted' GROUP BY genre ORDER BY cnt DESC, genre ASC".to_string()
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(GenreCount {
                genre: r.get(0)?,
                count: r.get::<_, i64>(1)? as usize,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn dashboard_stats(&self) -> Result<DashboardStats> {
        self.dashboard_stats_filtered(false)
    }

    pub fn dashboard_stats_filtered(&self, hide_loops: bool) -> Result<DashboardStats> {
        let conn = self.conn.lock().unwrap();
        let loops_clause = if hide_loops { EXCLUDE_LOOPS_SQL } else { "" };
        let total_tracks: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM tracks WHERE 1=1{loops_clause}"),
            [],
            |r| r.get(0),
        )?;
        let sorted_tracks: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM tracks WHERE status = 'Sorted'{loops_clause}"),
            [],
            |r| r.get(0),
        )?;
        let unknown_tracks: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM tracks WHERE status = 'Unknown'{loops_clause}"),
            [],
            |r| r.get(0),
        )?;
        let dupe_tracks: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM tracks WHERE status = 'Dupe'{loops_clause}"),
            [],
            |r| r.get(0),
        )?;
        let distinct_genres: i64 = conn.query_row(
            &format!("SELECT COUNT(DISTINCT genre) FROM tracks WHERE status = 'Sorted'{loops_clause}"),
            [],
            |r| r.get(0),
        )?;
        let (pending_zips_count, pending_zips_bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(zip_size), 0) FROM pending_zips WHERE status = 'PendingConfirmation'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;

        Ok(DashboardStats {
            total_tracks: total_tracks as usize,
            sorted_tracks: sorted_tracks as usize,
            unknown_tracks: unknown_tracks as usize,
            dupe_tracks: dupe_tracks as usize,
            distinct_genres: distinct_genres as usize,
            pending_zips_count: pending_zips_count as usize,
            pending_zips_bytes: pending_zips_bytes as u64,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_pending_zip(
        &self,
        zip_path: &Path,
        zip_size: u64,
        zip_mtime: i64,
        extracted_count: usize,
        verified_count: usize,
        non_audio_files: &[String],
        extracted_destinations: &[String],
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let path_str = zip_path.to_string_lossy().to_string();
        let non_audio_json = serde_json::to_string(non_audio_files)?;
        let dests_json = serde_json::to_string(extracted_destinations)?;

        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO pending_zips (
                zip_path, zip_size, zip_mtime, extracted_count, verified_count,
                non_audio_files_json, extracted_destinations_json, status, created_at, resolved_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'PendingConfirmation', ?8, NULL)
            ON CONFLICT(zip_path) DO UPDATE SET
                zip_size = excluded.zip_size,
                zip_mtime = excluded.zip_mtime,
                extracted_count = excluded.extracted_count,
                verified_count = excluded.verified_count,
                non_audio_files_json = excluded.non_audio_files_json,
                extracted_destinations_json = excluded.extracted_destinations_json,
                status = 'PendingConfirmation',
                created_at = excluded.created_at,
                resolved_at = NULL
            "#,
            params![
                path_str,
                zip_size as i64,
                zip_mtime,
                extracted_count as i64,
                verified_count as i64,
                non_audio_json,
                dests_json,
                now
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Returns true if this exact ZIP (same normalized path, size, and mtime within 2s)
    /// has already been verified, queued, or recorded in the source scan ledger.
    pub fn is_zip_already_processed(
        &self,
        zip_path: &Path,
        zip_size: u64,
        zip_mtime: i64,
    ) -> Result<bool> {
        self.is_zip_already_processed_filtered(zip_path, zip_size, zip_mtime, true)
    }

    pub fn is_zip_already_processed_filtered(
        &self,
        zip_path: &Path,
        zip_size: u64,
        zip_mtime: i64,
        include_skipped_empty: bool,
    ) -> Result<bool> {
        let norm_target = normalize_db_path(zip_path);
        let conn = self.conn.lock().unwrap();

        // Check exact path first, then normalized scan across pending_zips for case-insensitivity
        let raw_str = zip_path.to_string_lossy().to_string();
        if let Some((sz, mt)) = conn
            .query_row(
                "SELECT zip_size, zip_mtime FROM pending_zips WHERE zip_path = ?1",
                params![raw_str],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?
        {
            if sz == zip_size as i64 && mtimes_match(mt, zip_mtime) {
                return Ok(true);
            }
        }

        let mut stmt = conn.prepare("SELECT zip_path, zip_size, zip_mtime FROM pending_zips")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (p_str, sz, mt) = row?;
            if normalize_stored_path(&p_str) == norm_target
                && sz == zip_size as i64
                && mtimes_match(mt, zip_mtime)
            {
                return Ok(true);
            }
        }
        drop(stmt);

        let scan_sql = if include_skipped_empty {
            "SELECT file_size, file_mtime FROM scanned_source_files WHERE file_path = ?1"
        } else {
            "SELECT file_size, file_mtime FROM scanned_source_files WHERE file_path = ?1 AND status != 'skipped_empty'"
        };
        let mut scan_stmt = conn.prepare(scan_sql)?;
        let scan_rows = scan_stmt.query_map(params![norm_target], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })?;
        for row in scan_rows {
            let (sz, mt) = row?;
            if sz == zip_size as i64 && mtimes_match(mt, zip_mtime) {
                return Ok(true);
            }
        }

        Ok(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_scanned_source_file(
        &self,
        source_root: &Path,
        file_path: &Path,
        file_kind: &str,
        file_size: u64,
        file_mtime: i64,
        status: &str,
        note: Option<&str>,
    ) -> Result<()> {
        let norm_root = normalize_db_path(source_root);
        let norm_file = normalize_db_path(file_path);
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO scanned_source_files (
                source_root, file_path, file_kind, file_size, file_mtime, status, note, scanned_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(source_root, file_path) DO UPDATE SET
                file_kind = excluded.file_kind,
                file_size = excluded.file_size,
                file_mtime = excluded.file_mtime,
                status = excluded.status,
                note = excluded.note,
                scanned_at = excluded.scanned_at
            "#,
            params![
                norm_root,
                norm_file,
                file_kind,
                file_size as i64,
                file_mtime,
                status,
                note,
                now
            ],
        )?;
        Ok(())
    }

    /// Preloads all previously scanned `(normalized_file_path -> (file_size, file_mtime))`
    /// entries for `source_root`, including backwards-compatible backfill from `pending_zips`.
    pub fn load_scanned_map_for_root(
        &self,
        source_root: &Path,
    ) -> Result<HashMap<String, (u64, i64)>> {
        self.load_scanned_map_for_root_filtered(source_root, true)
    }

    /// Preloads previously scanned entries for `source_root`, optionally excluding `skipped_empty`
    /// archive records (used in Packs & Apps mode so preset/MIDI ZIPs are still extracted).
    pub fn load_scanned_map_for_root_filtered(
        &self,
        source_root: &Path,
        include_skipped_empty: bool,
    ) -> Result<HashMap<String, (u64, i64)>> {
        let norm_root = normalize_db_path(source_root);
        let conn = self.conn.lock().unwrap();
        let mut map = HashMap::new();

        // Backfill from pending_zips first so previously extracted ZIPs are skipped immediately
        {
            let mut pz_stmt =
                conn.prepare("SELECT zip_path, zip_size, zip_mtime FROM pending_zips")?;
            let rows = pz_stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (zip_path, sz, mt) = row?;
                let norm_zip = normalize_stored_path(&zip_path);
                if path_is_under(&norm_zip, &norm_root) {
                    map.insert(norm_zip, (sz, mt));
                }
            }
        }

        // Authoritative scanned_source_files overrides backfill if newer
        {
            let sql = if include_skipped_empty {
                "SELECT file_path, file_size, file_mtime FROM scanned_source_files WHERE source_root = ?1"
            } else {
                "SELECT file_path, file_size, file_mtime FROM scanned_source_files WHERE source_root = ?1 AND status != 'skipped_empty'"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map(params![norm_root], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (fp, sz, mt) = row?;
                map.insert(fp, (sz, mt));
            }
        }

        Ok(map)
    }

    pub fn is_source_file_already_scanned(
        &self,
        source_root: &Path,
        file_path: &Path,
        file_size: u64,
        file_mtime: i64,
    ) -> Result<bool> {
        let norm_root = normalize_db_path(source_root);
        let norm_file = normalize_db_path(file_path);
        let conn = self.conn.lock().unwrap();

        let row: Option<(i64, i64)> = conn
            .query_row(
                "SELECT file_size, file_mtime FROM scanned_source_files WHERE source_root = ?1 AND file_path = ?2",
                params![norm_root, norm_file],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((sz, mt)) = row {
            if sz == file_size as i64 && mtimes_match(mt, file_mtime) {
                return Ok(true);
            }
        }

        let mut pz_stmt =
            conn.prepare("SELECT zip_path, zip_size, zip_mtime FROM pending_zips")?;
        let rows = pz_stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (p_str, sz, mt) = row?;
            if normalize_stored_path(&p_str) == norm_file
                && sz == file_size as i64
                && mtimes_match(mt, file_mtime)
            {
                return Ok(true);
            }
        }

        Ok(false)
    }

    pub fn record_scanned_zip_entry(
        &self,
        source_root: &Path,
        zip_path: &Path,
        entry_path: &str,
        entry_size: u64,
        entry_crc32: u32,
        dest_path: &Path,
    ) -> Result<()> {
        let norm_root = normalize_db_path(source_root);
        let norm_zip = normalize_db_path(zip_path);
        let norm_entry = normalize_zip_entry_key(entry_path);
        let dest_str = dest_path.to_string_lossy().to_string();
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO scanned_zip_entries (
                source_root, zip_path, entry_path, entry_size, entry_crc32, dest_path, scanned_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(source_root, zip_path, entry_path, entry_crc32) DO UPDATE SET
                dest_path = excluded.dest_path,
                scanned_at = excluded.scanned_at
            "#,
            params![
                norm_root,
                norm_zip,
                norm_entry,
                entry_size as i64,
                entry_crc32 as i64,
                dest_str,
                now
            ],
        )?;
        Ok(())
    }

    pub fn load_scanned_zip_entries(
        &self,
        source_root: &Path,
        zip_path: &Path,
    ) -> Result<HashSet<(String, u32)>> {
        let norm_root = normalize_db_path(source_root);
        let norm_zip = normalize_db_path(zip_path);
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT entry_path, entry_crc32 FROM scanned_zip_entries WHERE source_root = ?1 AND zip_path = ?2",
        )?;
        let rows = stmt.query_map(params![norm_root, norm_zip], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u32))
        })?;
        let mut out = HashSet::new();
        for row in rows {
            out.insert(row?);
        }
        Ok(out)
    }

    pub fn count_scanned_for_root(&self, source_root: &Path) -> Result<usize> {
        let map = self.load_scanned_map_for_root(source_root)?;
        Ok(map.len())
    }

    pub fn clear_scanned_history_for_root(&self, source_root: &Path) -> Result<usize> {
        let norm_root = normalize_db_path(source_root);
        let conn = self.conn.lock().unwrap();
        let deleted_files = conn.execute(
            "DELETE FROM scanned_source_files WHERE source_root = ?1",
            params![norm_root],
        )?;
        let _ = conn.execute(
            "DELETE FROM scanned_zip_entries WHERE source_root = ?1",
            params![norm_root],
        )?;
        Ok(deleted_files)
    }

    pub fn list_pending_zips(&self) -> Result<Vec<PendingZipRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT * FROM pending_zips WHERE status = 'PendingConfirmation' ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], row_to_pending_zip)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_pending_zip_by_id(&self, id: i64) -> Result<Option<PendingZipRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT * FROM pending_zips WHERE id = ?1",
            params![id],
            row_to_pending_zip,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn mark_zip_status(&self, id: i64, status: ZipCleanupStatus) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE pending_zips SET status = ?1, resolved_at = ?2 WHERE id = ?3",
            params![status.as_str(), now, id],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_ambiguous_zip(
        &self,
        zip_path: &Path,
        zip_size: u64,
        zip_mtime: i64,
        audio_count: usize,
        total_entries: usize,
        avg_duration_secs: Option<f64>,
        reason: &str,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let path_str = zip_path.to_string_lossy().to_string();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO ambiguous_zips (
                zip_path, zip_size, zip_mtime, audio_count, total_entries, avg_duration_secs, reason, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(zip_path) DO UPDATE SET
                zip_size = excluded.zip_size,
                zip_mtime = excluded.zip_mtime,
                audio_count = excluded.audio_count,
                total_entries = excluded.total_entries,
                avg_duration_secs = excluded.avg_duration_secs,
                reason = excluded.reason,
                created_at = excluded.created_at
            "#,
            params![
                path_str,
                zip_size as i64,
                zip_mtime,
                audio_count as i64,
                total_entries as i64,
                avg_duration_secs,
                reason,
                now,
            ],
        )?;
        Ok(())
    }

    pub fn list_ambiguous_zips(&self) -> Result<Vec<AmbiguousZipRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, zip_path, zip_size, zip_mtime, audio_count, total_entries, avg_duration_secs, reason, created_at FROM ambiguous_zips ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AmbiguousZipRecord {
                id: r.get(0)?,
                zip_path: r.get(1)?,
                zip_size: r.get::<_, i64>(2)? as u64,
                zip_mtime: r.get(3)?,
                audio_count: r.get::<_, i64>(4)? as usize,
                total_entries: r.get::<_, i64>(5)? as usize,
                avg_duration_secs: r.get(6)?,
                reason: r.get(7)?,
                created_at: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_ambiguous_zip_by_id(&self, id: i64) -> Result<Option<AmbiguousZipRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, zip_path, zip_size, zip_mtime, audio_count, total_entries, avg_duration_secs, reason, created_at FROM ambiguous_zips WHERE id = ?1",
            params![id],
            |r| {
                Ok(AmbiguousZipRecord {
                    id: r.get(0)?,
                    zip_path: r.get(1)?,
                    zip_size: r.get::<_, i64>(2)? as u64,
                    zip_mtime: r.get(3)?,
                    audio_count: r.get::<_, i64>(4)? as usize,
                    total_entries: r.get::<_, i64>(5)? as usize,
                    avg_duration_secs: r.get(6)?,
                    reason: r.get(7)?,
                    created_at: r.get(8)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn delete_ambiguous_zip(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM ambiguous_zips WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn log_activity(
        &self,
        level: &str,
        action: &str,
        message: &str,
        source_path: Option<&Path>,
        dest_path: Option<&Path>,
        batch_id: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO activity_log (timestamp, level, action, message, source_path, dest_path, batch_id)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                now,
                level,
                action,
                message,
                source_path.map(|p| p.to_string_lossy().to_string()),
                dest_path.map(|p| p.to_string_lossy().to_string()),
                batch_id,
            ],
        )?;
        Ok(())
    }

    pub fn list_activity(&self, limit: usize) -> Result<Vec<ActivityRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT * FROM activity_log ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(ActivityRecord {
                id: r.get(0)?,
                timestamp: r.get(1)?,
                level: r.get(2)?,
                action: r.get(3)?,
                message: r.get(4)?,
                source_path: r.get(5)?,
                dest_path: r.get(6)?,
                batch_id: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn clear_activity_log(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let deleted = conn.execute("DELETE FROM activity_log", [])?;
        Ok(deleted)
    }

    /// Returns tracks from the most recent loose-file processing batch eligible for undo.
    pub fn last_undoable_batch_tracks(&self) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let latest_batch: Option<String> = conn
            .query_row(
                "SELECT batch_id FROM tracks WHERE source_zip IS NULL AND batch_id != 'existing_sync' ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let Some(batch_id) = latest_batch else {
            return Ok(Vec::new());
        };
        let mut stmt = conn.prepare(
            "SELECT * FROM tracks WHERE batch_id = ?1 AND source_zip IS NULL ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![batch_id], row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn remove_missing_tracks_under(&self, output_dir: &Path) -> Result<usize> {
        let prefix = output_dir.to_string_lossy().to_string();
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT id, file_path FROM tracks WHERE file_path LIKE ?1")?;
        let like_pat = format!("{prefix}%");
        let rows = stmt.query_map(params![like_pat], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut missing_ids = Vec::new();
        for row in rows {
            let (id, path_str) = row?;
            if !PathBuf::from(&path_str).exists() {
                missing_ids.push(id);
            }
        }
        drop(stmt);

        let count = missing_ids.len();
        for id in missing_ids {
            conn.execute("DELETE FROM tracks WHERE id = ?1", params![id])?;
        }
        Ok(count)
    }

    /// Verifies all track rows and pending ZIP rows against disk, removing any track rows
    /// (and cascading `regene_proposals`) and resolving any pending ZIP rows whose files no
    /// longer exist on an accessible drive/volume.
    pub fn prune_missing_references(&self) -> Result<(usize, usize, usize)> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;

        let track_rows: Vec<(i64, String)> = {
            let mut stmt = tx.prepare("SELECT id, file_path FROM tracks")?;
            let mapped = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        };
        let checked_tracks = track_rows.len();
        let mut missing_track_ids = Vec::new();
        for (id, file_path) in track_rows {
            let p = Path::new(&file_path);
            if parent_root_accessible(p) && !p.is_file() {
                missing_track_ids.push(id);
            }
        }
        let removed_tracks = missing_track_ids.len();
        for id in missing_track_ids {
            tx.execute("DELETE FROM tracks WHERE id = ?1", params![id])?;
        }

        let zip_rows: Vec<(i64, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, zip_path FROM pending_zips WHERE status = 'PendingConfirmation'",
            )?;
            let mapped = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        };
        let now = Utc::now().to_rfc3339();
        let mut removed_pending_zips = 0usize;
        for (id, zip_path) in zip_rows {
            let p = Path::new(&zip_path);
            if parent_root_accessible(p) && !p.is_file() {
                tx.execute(
                    "UPDATE pending_zips SET status = 'DeletedPermanent', resolved_at = ?1 WHERE id = ?2",
                    params![now, id],
                )?;
                removed_pending_zips += 1;
            }
        }

        let amb_rows: Vec<(i64, String)> = {
            let mut stmt = tx.prepare("SELECT id, zip_path FROM ambiguous_zips")?;
            let mapped = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        };
        for (id, zip_path) in amb_rows {
            let p = Path::new(&zip_path);
            if parent_root_accessible(p) && !p.is_file() {
                tx.execute("DELETE FROM ambiguous_zips WHERE id = ?1", params![id])?;
            }
        }

        tx.commit()?;
        Ok((checked_tracks, removed_tracks, removed_pending_zips))
    }

    pub fn list_tracks_for_regene(
        &self,
        scope: &ReGenreScope,
        force_reanalyze: bool,
    ) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from("SELECT t.* FROM tracks t WHERE t.status != 'Dupe'");
        let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();

        if !append_regene_scope_filter(&mut sql, &mut bind_vals, scope) {
            return Ok(Vec::new());
        }

        if !force_reanalyze {
            sql.push_str(
                " AND NOT EXISTS (SELECT 1 FROM regene_proposals r WHERE r.track_id = t.id)",
            );
        }

        sql.push_str(" ORDER BY t.id ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_regene_proposal(&self, proposal: &ReGenreProposal) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let runner_ups_json = serde_json::to_string(&proposal.runner_ups)?;
        let decision_str = proposal.decision.as_db_str();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM regene_proposals WHERE track_id = ?1",
            params![proposal.track_id],
        )?;
        tx.execute(
            r#"
            INSERT INTO regene_proposals (
                track_id, current_genre, proposed_genre, confidence,
                runner_ups_json, analyzer_model, decision, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
            params![
                proposal.track_id,
                proposal.current_genre,
                proposal.proposed_genre,
                proposal.confidence,
                runner_ups_json,
                proposal.analyzer_model,
                decision_str,
                now,
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn upsert_regene_proposals_batch(&self, proposals: &[ReGenreProposal]) -> Result<()> {
        if proposals.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut del_stmt = tx.prepare("DELETE FROM regene_proposals WHERE track_id = ?1")?;
            let mut ins_stmt = tx.prepare(
                r#"
                INSERT INTO regene_proposals (
                    track_id, current_genre, proposed_genre, confidence,
                    runner_ups_json, analyzer_model, decision, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                "#,
            )?;
            for proposal in proposals {
                let runner_ups_json = serde_json::to_string(&proposal.runner_ups)?;
                let decision_str = proposal.decision.as_db_str();
                del_stmt.execute(params![proposal.track_id])?;
                ins_stmt.execute(params![
                    proposal.track_id,
                    proposal.current_genre,
                    proposal.proposed_genre,
                    proposal.confidence,
                    runner_ups_json,
                    proposal.analyzer_model,
                    decision_str,
                    now,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_regene_proposals(
        &self,
        filter_group: Option<&str>,
    ) -> Result<Vec<ReGenreProposalRow>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from(
            r#"
            SELECT
                r.id, r.track_id, t.file_path, t.file_name, t.extension,
                t.artist, t.title, t.album, t.bpm, t.duration_secs,
                t.comment, t.musical_key, t.file_size, t.genre_source, t.status, t.processed_at,
                r.current_genre, r.proposed_genre,
                r.confidence, r.runner_ups_json, r.analyzer_model, r.decision, r.created_at
            FROM regene_proposals r
            INNER JOIN tracks t ON t.id = r.track_id
            WHERE 1=1
            "#,
        );
        match filter_group {
            Some("Pending") => sql.push_str(" AND r.decision = 'Pending'"),
            Some("Approved") => {
                sql.push_str(" AND (r.decision = 'Approved' OR r.decision LIKE 'Overridden:%')")
            }
            Some("Kept") => sql.push_str(" AND r.decision = 'KeptOriginal'"),
            Some("Applied") => sql.push_str(" AND r.decision = 'Applied'"),
            Some("Matched") => sql.push_str(" AND r.decision = 'Matched'"),
            _ => {}
        }
        sql.push_str(" ORDER BY r.confidence DESC, r.id DESC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            let status_str: String = r.get(14)?;
            let runner_json: String = r.get(19)?;
            let decision_str: String = r.get(21)?;
            Ok(ReGenreProposalRow {
                id: r.get(0)?,
                track_id: r.get(1)?,
                has_proposal: true,
                file_path: r.get(2)?,
                file_name: r.get(3)?,
                extension: r.get(4)?,
                artist: r.get(5)?,
                title: r.get(6)?,
                album: r.get(7)?,
                bpm: r.get(8)?,
                duration_secs: r.get(9)?,
                comment: r.get(10)?,
                musical_key: r.get(11)?,
                file_size: r.get::<_, i64>(12)? as u64,
                genre_source: r.get(13)?,
                status: TrackStatus::from_db_str(&status_str),
                processed_at: r.get(15)?,
                current_genre: r.get(16)?,
                proposed_genre: r.get(17)?,
                confidence: r.get(18)?,
                runner_ups: serde_json::from_str(&runner_json).unwrap_or_default(),
                analyzer_model: r.get(20)?,
                decision: ReGenreDecision::from_db_str(&decision_str),
                created_at: r.get(22)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Lists every non-duplicate library track left-joined with any Re-genre Lab proposal,
    /// optionally filtered by `hide_loops` and exact `t.genre`.
    pub fn list_all_tracks_with_regene(
        &self,
        hide_loops: bool,
        genre_filter: Option<&str>,
    ) -> Result<Vec<ReGenreProposalRow>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from(
            r#"
            SELECT
                r.id,
                t.id,
                t.file_path,
                t.file_name,
                t.extension,
                t.artist,
                t.title,
                t.album,
                t.bpm,
                t.duration_secs,
                t.comment,
                t.musical_key,
                t.file_size,
                t.genre_source,
                t.status,
                t.processed_at,
                t.genre,
                COALESCE(r.proposed_genre, ''),
                COALESCE(r.confidence, -1.0),
                COALESCE(r.runner_ups_json, '[]'),
                COALESCE(r.analyzer_model, ''),
                r.decision,
                COALESCE(r.created_at, t.processed_at)
            FROM tracks t
            LEFT JOIN regene_proposals r ON r.track_id = t.id
            WHERE t.status != 'Dupe'
            "#,
        );
        if hide_loops {
            sql.push_str(EXCLUDE_LOOPS_SQL);
        }
        let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(g) = genre_filter.map(str::trim).filter(|g| !g.is_empty()) {
            sql.push_str(" AND t.genre = ?");
            bind_vals.push(rusqlite::types::Value::Text(g.to_string()));
        }
        sql.push_str(
            r#"
            ORDER BY
                CASE WHEN r.id IS NOT NULL THEN 0 ELSE 1 END ASC,
                CASE WHEN r.decision = 'Pending' THEN 0
                     WHEN r.decision = 'Approved' OR r.decision LIKE 'Overridden:%' THEN 1
                     WHEN r.decision = 'KeptOriginal' THEN 2
                     WHEN r.decision = 'Applied' THEN 3
                     WHEN r.decision = 'Matched' THEN 4
                     ELSE 5 END ASC,
                COALESCE(r.confidence, -1.0) DESC,
                t.id DESC
            "#,
        );

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), |r| {
            let prop_id: Option<i64> = r.get(0)?;
            let status_str: String = r.get(14)?;
            let runner_json: String = r.get(19)?;
            let decision_opt: Option<String> = r.get(21)?;
            Ok(ReGenreProposalRow {
                id: prop_id.unwrap_or(0),
                track_id: r.get(1)?,
                has_proposal: prop_id.is_some(),
                file_path: r.get(2)?,
                file_name: r.get(3)?,
                extension: r.get(4)?,
                artist: r.get(5)?,
                title: r.get(6)?,
                album: r.get(7)?,
                bpm: r.get(8)?,
                duration_secs: r.get(9)?,
                comment: r.get(10)?,
                musical_key: r.get(11)?,
                file_size: r.get::<_, i64>(12)? as u64,
                genre_source: r.get(13)?,
                status: TrackStatus::from_db_str(&status_str),
                processed_at: r.get(15)?,
                current_genre: r.get(16)?,
                proposed_genre: r.get(17)?,
                confidence: r.get(18)?,
                runner_ups: serde_json::from_str(&runner_json).unwrap_or_default(),
                analyzer_model: r.get(20)?,
                decision: decision_opt
                    .as_deref()
                    .map(ReGenreDecision::from_db_str)
                    .unwrap_or(ReGenreDecision::Pending),
                created_at: r.get(22)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn set_regene_decision(
        &self,
        proposal_id: i64,
        decision: &ReGenreDecision,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE regene_proposals SET decision = ?1 WHERE id = ?2",
            params![decision.as_db_str(), proposal_id],
        )?;
        Ok(())
    }

    pub fn mark_regene_proposal_applied_for_track(
        &self,
        track_id: i64,
        applied_genre: &str,
    ) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let updated = conn.execute(
            "UPDATE regene_proposals SET decision = 'Applied', proposed_genre = ?1 WHERE track_id = ?2",
            params![applied_genre.trim(), track_id],
        )?;
        Ok(updated)
    }

    pub fn bulk_set_regene_decision(
        &self,
        min_confidence: Option<f32>,
        decision: &ReGenreDecision,
    ) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let changed = match min_confidence {
            Some(min_c) => conn.execute(
                "UPDATE regene_proposals SET decision = ?1 WHERE decision = 'Pending' AND confidence >= ?2",
                params![decision.as_db_str(), min_c],
            )?,
            None => conn.execute(
                "UPDATE regene_proposals SET decision = ?1 WHERE decision = 'Pending'",
                params![decision.as_db_str()],
            )?,
        };
        Ok(changed)
    }

    pub fn regene_counts(&self) -> Result<ReGenreCounts> {
        self.regene_counts_filtered(false)
    }

    pub fn regene_counts_filtered(&self, hide_loops: bool) -> Result<ReGenreCounts> {
        let conn = self.conn.lock().unwrap();
        let mut counts = ReGenreCounts::default();
        let mut stmt = conn
            .prepare("SELECT decision, COUNT(*) FROM regene_proposals GROUP BY decision")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
        })?;
        for row in rows {
            let (dec, cnt) = row?;
            if dec == "Pending" {
                counts.pending += cnt;
            } else if dec == "Approved" || dec.starts_with("Overridden:") {
                counts.approved += cnt;
            } else if dec == "KeptOriginal" {
                counts.kept += cnt;
            } else if dec == "Applied" {
                counts.applied += cnt;
            } else if dec == "Matched" {
                counts.matched += cnt;
            }
        }
        let loops_clause = if hide_loops { EXCLUDE_LOOPS_SQL } else { "" };
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM tracks WHERE status != 'Dupe'{loops_clause}"),
            [],
            |r| r.get(0),
        )?;
        counts.total_library_tracks = total.max(0) as usize;
        Ok(counts)
    }

    pub fn update_track_after_retag(
        &self,
        id: i64,
        new_path: &Path,
        new_genre: &str,
        new_size: u64,
        new_hash: &str,
    ) -> Result<()> {
        let path_str = new_path.to_string_lossy().to_string();
        let file_name = new_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let file_mtime = file_mtime_epoch(new_path);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            UPDATE tracks
            SET file_path = ?1,
                file_name = ?2,
                genre = ?3,
                raw_tag_genre = ?3,
                genre_source = 'Re-genre AI',
                status = 'Sorted',
                file_size = ?4,
                file_mtime = ?5,
                blake3_hash = ?6
            WHERE id = ?7
            "#,
            params![
                path_str,
                file_name,
                new_genre,
                new_size as i64,
                file_mtime,
                new_hash,
                id
            ],
        )?;
        Ok(())
    }

    pub fn list_indexed_track_stamps(&self) -> Result<TrackStampMap> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, file_path, file_size, file_mtime FROM tracks")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? as u64,
                r.get::<_, Option<i64>>(3)?,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, path, size, mtime) = row?;
            out.insert(normalize_stored_path(&path), (id, size, mtime));
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_track_metadata_in_place(
        &self,
        id: i64,
        genre: &str,
        raw_tag_genre: Option<&str>,
        genre_source: &str,
        artist: Option<&str>,
        title: Option<&str>,
        album: Option<&str>,
        bpm: Option<f64>,
        comment: Option<&str>,
        musical_key: Option<&str>,
        status: TrackStatus,
        file_size: u64,
        file_mtime: Option<i64>,
        blake3_hash: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            UPDATE tracks
            SET genre = ?1,
                raw_tag_genre = ?2,
                genre_source = ?3,
                artist = ?4,
                title = ?5,
                album = ?6,
                bpm = ?7,
                comment = ?8,
                musical_key = ?9,
                status = ?10,
                file_size = ?11,
                file_mtime = ?12,
                blake3_hash = COALESCE(?13, blake3_hash)
            WHERE id = ?14
            "#,
            params![
                genre,
                raw_tag_genre,
                genre_source,
                artist,
                title,
                album,
                bpm,
                comment,
                musical_key,
                status.as_str(),
                file_size as i64,
                file_mtime,
                blake3_hash,
                id
            ],
        )?;
        Ok(())
    }

    pub fn get_regene_proposal_snapshot_by_id(
        &self,
        proposal_id: i64,
    ) -> Result<Option<ProposalSnapshot>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT id, track_id, current_genre, proposed_genre, confidence, runner_ups_json, analyzer_model, decision, created_at FROM regene_proposals WHERE id = ?1",
                params![proposal_id],
                |r| {
                    let dec_str: String = r.get(7)?;
                    Ok(ProposalSnapshot {
                        id: r.get(0)?,
                        track_id: r.get(1)?,
                        current_genre: r.get(2)?,
                        proposed_genre: r.get(3)?,
                        confidence: r.get(4)?,
                        runner_ups_json: r.get(5)?,
                        analyzer_model: r.get(6)?,
                        decision: ReGenreDecision::from_db_str(&dec_str),
                        created_at: r.get(8)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn get_regene_proposal_snapshot_for_track(
        &self,
        track_id: i64,
    ) -> Result<Option<ProposalSnapshot>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT id, track_id, current_genre, proposed_genre, confidence, runner_ups_json, analyzer_model, decision, created_at FROM regene_proposals WHERE track_id = ?1 LIMIT 1",
                params![track_id],
                |r| {
                    let dec_str: String = r.get(7)?;
                    Ok(ProposalSnapshot {
                        id: r.get(0)?,
                        track_id: r.get(1)?,
                        current_genre: r.get(2)?,
                        proposed_genre: r.get(3)?,
                        confidence: r.get(4)?,
                        runner_ups_json: r.get(5)?,
                        analyzer_model: r.get(6)?,
                        decision: ReGenreDecision::from_db_str(&dec_str),
                        created_at: r.get(8)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_pending_regene_proposal_decisions(
        &self,
        min_confidence: Option<f32>,
    ) -> Result<Vec<(i64, ReGenreDecision)>> {
        let conn = self.conn.lock().unwrap();
        let mut out = Vec::new();
        match min_confidence {
            Some(min_c) => {
                let mut stmt = conn.prepare(
                    "SELECT id, decision FROM regene_proposals WHERE decision = 'Pending' AND confidence >= ?1",
                )?;
                let rows = stmt.query_map(params![min_c], |r| {
                    let dec: String = r.get(1)?;
                    Ok((r.get(0)?, ReGenreDecision::from_db_str(&dec)))
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, decision FROM regene_proposals WHERE decision = 'Pending'",
                )?;
                let rows = stmt.query_map([], |r| {
                    let dec: String = r.get(1)?;
                    Ok((r.get(0)?, ReGenreDecision::from_db_str(&dec)))
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    pub fn list_approved_regene_proposal_snapshots(
        &self,
    ) -> Result<Vec<(i64, i64, ReGenreDecision, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, track_id, decision, proposed_genre FROM regene_proposals WHERE decision = 'Approved' OR decision LIKE 'Overridden:%'",
        )?;
        let rows = stmt.query_map([], |r| {
            let dec: String = r.get(2)?;
            Ok((
                r.get(0)?,
                r.get(1)?,
                ReGenreDecision::from_db_str(&dec),
                r.get(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn restore_regene_proposal_decision_and_genre(
        &self,
        proposal_id: i64,
        decision: &ReGenreDecision,
        proposed_genre: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE regene_proposals SET decision = ?1, proposed_genre = ?2 WHERE id = ?3",
            params![decision.as_db_str(), proposed_genre, proposal_id],
        )?;
        Ok(())
    }

    pub fn restore_regene_proposal_snapshot(&self, snap: &ProposalSnapshot) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM regene_proposals WHERE track_id = ?1",
            params![snap.track_id],
        )?;
        tx.execute(
            r#"
            INSERT INTO regene_proposals (
                id, track_id, current_genre, proposed_genre, confidence,
                runner_ups_json, analyzer_model, decision, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
            params![
                snap.id,
                snap.track_id,
                snap.current_genre,
                snap.proposed_genre,
                snap.confidence,
                snap.runner_ups_json,
                snap.analyzer_model,
                snap.decision.as_db_str(),
                snap.created_at,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn restore_track_state(
        &self,
        track: &TrackRecord,
        file_size: u64,
        file_mtime: Option<i64>,
        blake3_hash: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            UPDATE tracks
            SET file_path = ?1,
                file_name = ?2,
                genre = ?3,
                raw_tag_genre = ?4,
                genre_source = ?5,
                artist = ?6,
                title = ?7,
                album = ?8,
                bpm = ?9,
                comment = ?10,
                musical_key = ?11,
                status = ?12,
                file_size = ?13,
                file_mtime = ?14,
                blake3_hash = COALESCE(?15, blake3_hash)
            WHERE id = ?16
            "#,
            params![
                track.file_path,
                track.file_name,
                track.genre,
                track.raw_tag_genre,
                track.genre_source,
                track.artist,
                track.title,
                track.album,
                track.bpm,
                track.comment,
                track.musical_key,
                track.status.as_str(),
                file_size as i64,
                file_mtime,
                blake3_hash,
                track.id,
            ],
        )?;
        Ok(())
    }

    pub fn restore_deleted_track(&self, track: &TrackRecord) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT OR REPLACE INTO tracks (
                id, file_path, original_path, source_zip, file_name, extension,
                file_size, blake3_hash, genre, genre_source, raw_tag_genre,
                artist, title, album, bpm, duration_secs,
                comment, musical_key, file_mtime,
                status, duplicate_of_path, processed_at, batch_id
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6,
                ?7, ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19,
                ?20, ?21, ?22, ?23
            )
            "#,
            params![
                track.id,
                track.file_path,
                track.original_path,
                track.source_zip,
                track.file_name,
                track.extension,
                track.file_size as i64,
                track.blake3_hash,
                track.genre,
                track.genre_source,
                track.raw_tag_genre,
                track.artist,
                track.title,
                track.album,
                track.bpm,
                track.duration_secs,
                track.comment,
                track.musical_key,
                track.file_mtime,
                track.status.as_str(),
                track.duplicate_of_path,
                track.processed_at,
                track.batch_id,
            ],
        )?;
        Ok(())
    }

    pub fn get_ai_detection_snapshot_for_track(
        &self,
        track_id: i64,
    ) -> Result<Option<AiDetectionSnapshot>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT track_id, ai_probability, verdict, tag_hint, evidence, analyzer_model, analyzed_at FROM ai_detections WHERE track_id = ?1 LIMIT 1",
                params![track_id],
                |r| {
                    let v_str: String = r.get(2)?;
                    Ok(AiDetectionSnapshot {
                        track_id: r.get(0)?,
                        ai_probability: r.get(1)?,
                        verdict: AiVerdict::from_db_str(&v_str),
                        tag_hint: r.get(3)?,
                        evidence: r.get(4)?,
                        analyzer_model: r.get(5)?,
                        analyzed_at: r.get(6)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn restore_ai_detection_snapshot(&self, snap: &AiDetectionSnapshot) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO ai_detections (
                track_id, ai_probability, verdict, tag_hint, evidence, analyzer_model, analyzed_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(track_id) DO UPDATE SET
                ai_probability = excluded.ai_probability,
                verdict = excluded.verdict,
                tag_hint = excluded.tag_hint,
                evidence = excluded.evidence,
                analyzer_model = excluded.analyzer_model,
                analyzed_at = excluded.analyzed_at
            "#,
            params![
                snap.track_id,
                snap.ai_probability,
                snap.verdict.as_db_str(),
                snap.tag_hint,
                snap.evidence,
                snap.analyzer_model,
                snap.analyzed_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_playlist_memberships_for_track(&self, track_id: i64) -> Result<Vec<(i64, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT playlist_id, position FROM playlist_items WHERE track_id = ?1",
        )?;
        let rows = stmt.query_map(params![track_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn restore_playlist_memberships(
        &self,
        track_id: i64,
        memberships: &[(i64, i64)],
    ) -> Result<()> {
        if memberships.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO playlist_items (playlist_id, track_id, position, added_at) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for &(playlist_id, position) in memberships {
                let _ = stmt.execute(params![playlist_id, track_id, position, now]);
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_tracks_missing_bpm_or_duration(&self) -> Result<Vec<MissingTrackTiming>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, file_path, bpm, duration_secs FROM tracks WHERE bpm IS NULL OR duration_secs IS NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<f64>>(2)?,
                r.get::<_, Option<f64>>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn update_track_bpm_and_duration(
        &self,
        id: i64,
        bpm: Option<f64>,
        duration_secs: Option<f64>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE tracks SET bpm = ?1, duration_secs = ?2 WHERE id = ?3",
            params![bpm, duration_secs, id],
        )?;
        Ok(())
    }

    pub fn update_track_paths_for_moved_dir(&self, old_dir: &Path, new_dir: &Path) -> Result<usize> {
        let norm_old = normalize_maybe_moved_path(old_dir);
        let old_comp_count = Path::new(&norm_old).components().count();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        let candidates: Vec<(i64, String)> = {
            let mut stmt = tx.prepare("SELECT id, file_path FROM tracks")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            out
        };

        let mut updated = 0usize;
        for (id, fp) in candidates {
            let fp_clean = fp.strip_prefix(r"\\?\").unwrap_or(&fp);
            let norm_fp = normalize_maybe_moved_path(Path::new(fp_clean));
            if path_is_under(&norm_fp, &norm_old) {
                let mut rel = PathBuf::new();
                for comp in Path::new(fp_clean).components().skip(old_comp_count) {
                    rel.push(comp.as_os_str());
                }
                let updated_path = new_dir.join(rel);
                tx.execute(
                    "UPDATE tracks SET file_path = ?1 WHERE id = ?2",
                    params![updated_path.to_string_lossy().to_string(), id],
                )?;
                updated += 1;
            }
        }
        tx.commit()?;
        Ok(updated)
    }

    pub fn update_track_path_by_old_path(&self, old_path: &Path, new_path: &Path) -> Result<usize> {
        let norm_old = normalize_maybe_moved_path(old_path);
        let new_file_name = new_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let new_path_str = new_path.to_string_lossy().to_string();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        let candidates: Vec<(i64, String)> = {
            let mut stmt = tx.prepare("SELECT id, file_path FROM tracks")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            out
        };

        let mut updated = 0usize;
        for (id, fp) in candidates {
            let fp_clean = fp.strip_prefix(r"\\?\").unwrap_or(&fp);
            if normalize_maybe_moved_path(Path::new(fp_clean)) == norm_old {
                tx.execute(
                    "UPDATE tracks SET file_path = ?1, file_name = ?2 WHERE id = ?3",
                    params![new_path_str, new_file_name, id],
                )?;
                updated += 1;
            }
        }
        tx.commit()?;
        Ok(updated)
    }

    pub fn list_tracks_for_ai_scan(
        &self,
        scope: &ReGenreScope,
        force_rescan: bool,
        hide_loops: bool,
    ) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from("SELECT t.* FROM tracks t WHERE t.status != 'Dupe'");
        let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();

        if !append_regene_scope_filter(&mut sql, &mut bind_vals, scope) {
            return Ok(Vec::new());
        }

        if hide_loops && !matches!(scope, ReGenreScope::TrackIds(_)) {
            sql.push_str(EXCLUDE_LOOPS_SQL);
        }

        if !force_rescan {
            sql.push_str(" AND NOT EXISTS (SELECT 1 FROM ai_detections d WHERE d.track_id = t.id)");
        }

        sql.push_str(" ORDER BY t.id ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_ai_detection(
        &self,
        track_id: i64,
        analysis: &AiTrackAnalysis,
        verdict: AiVerdict,
        model_name: &str,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO ai_detections (
                track_id, ai_probability, verdict, evidence, tag_hint, analyzer_model, analyzed_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(track_id) DO UPDATE SET
                ai_probability = excluded.ai_probability,
                verdict = excluded.verdict,
                evidence = excluded.evidence,
                tag_hint = excluded.tag_hint,
                analyzer_model = excluded.analyzer_model,
                analyzed_at = excluded.analyzed_at
            "#,
            params![
                track_id,
                analysis.ai_probability,
                verdict.as_db_str(),
                analysis.evidence,
                analysis.tag_hint,
                model_name,
                now,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn upsert_ai_detections_batch(
        &self,
        items: &[(i64, AiTrackAnalysis, AiVerdict, String)],
    ) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO ai_detections (
                    track_id, ai_probability, verdict, evidence, tag_hint, analyzer_model, analyzed_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                ON CONFLICT(track_id) DO UPDATE SET
                    ai_probability = excluded.ai_probability,
                    verdict = excluded.verdict,
                    evidence = excluded.evidence,
                    tag_hint = excluded.tag_hint,
                    analyzer_model = excluded.analyzer_model,
                    analyzed_at = excluded.analyzed_at
                "#,
            )?;
            for (track_id, analysis, verdict, model_name) in items {
                stmt.execute(params![
                    track_id,
                    analysis.ai_probability,
                    verdict.as_db_str(),
                    analysis.evidence,
                    analysis.tag_hint,
                    model_name,
                    now,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_ai_detections(
        &self,
        verdict_filter: Option<&str>,
        search: &str,
    ) -> Result<Vec<AiDetectionRow>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from(
            r#"
            SELECT
                d.id, d.track_id, t.file_path, t.file_name, t.extension,
                t.artist, t.title, t.album, t.bpm, t.duration_secs,
                t.comment, t.musical_key, t.file_size, t.genre, t.genre_source,
                t.status, t.processed_at,
                d.ai_probability, d.verdict, d.evidence, d.tag_hint, d.analyzer_model, d.analyzed_at
            FROM ai_detections d
            INNER JOIN tracks t ON t.id = d.track_id
            WHERE d.ai_probability >= ?1
            "#,
        );
        let mut bind_vals: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Real(
            AI_VISIBLE_MIN_PROBABILITY as f64,
        )];

        if let Some(vf) = verdict_filter.filter(|s| !s.is_empty() && *s != "All") {
            sql.push_str(" AND d.verdict = ?");
            bind_vals.push(rusqlite::types::Value::Text(vf.to_string()));
        }

        let trimmed_search = search.trim();
        if !trimmed_search.is_empty() {
            let pattern = format!("%{}%", trimmed_search.to_lowercase());
            sql.push_str(
                " AND (LOWER(t.file_name) LIKE ? OR LOWER(t.genre) LIKE ? OR LOWER(COALESCE(t.artist,'')) LIKE ? OR LOWER(COALESCE(t.title,'')) LIKE ? OR LOWER(d.evidence) LIKE ?)",
            );
            for _ in 0..5 {
                bind_vals.push(rusqlite::types::Value::Text(pattern.clone()));
            }
        }

        sql.push_str(" ORDER BY d.ai_probability DESC, d.id DESC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), |r| {
            let status_str: String = r.get(15)?;
            let verdict_str: String = r.get(18)?;
            Ok(AiDetectionRow {
                id: r.get(0)?,
                track_id: r.get(1)?,
                file_path: r.get(2)?,
                file_name: r.get(3)?,
                extension: r.get(4)?,
                artist: r.get(5)?,
                title: r.get(6)?,
                album: r.get(7)?,
                bpm: r.get(8)?,
                duration_secs: r.get(9)?,
                comment: r.get(10)?,
                musical_key: r.get(11)?,
                file_size: r.get::<_, i64>(12)? as u64,
                genre: r.get(13)?,
                genre_source: r.get(14)?,
                status: TrackStatus::from_db_str(&status_str),
                processed_at: r.get(16)?,
                ai_probability: r.get(17)?,
                verdict: AiVerdict::from_db_str(&verdict_str),
                evidence: r.get(19)?,
                tag_hint: r.get(20)?,
                analyzer_model: r.get(21)?,
                analyzed_at: r.get(22)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn ai_detection_counts(&self) -> Result<AiDetectionCounts> {
        let conn = self.conn.lock().unwrap();
        let mut counts = AiDetectionCounts::default();
        let mut stmt = conn.prepare(
            "SELECT verdict, COUNT(*) FROM ai_detections WHERE ai_probability >= ?1 GROUP BY verdict",
        )?;
        let rows = stmt.query_map([AI_VISIBLE_MIN_PROBABILITY as f64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
        })?;
        for row in rows {
            let (v, cnt) = row?;
            counts.total += cnt;
            match AiVerdict::from_db_str(&v) {
                AiVerdict::LikelyAi => counts.likely_ai += cnt,
                AiVerdict::Uncertain => counts.uncertain += cnt,
                AiVerdict::LikelyHuman => counts.likely_human += cnt,
            }
        }
        Ok(counts)
    }

    pub fn ai_verdict_map(&self) -> Result<HashMap<i64, (AiVerdict, f32)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT track_id, verdict, ai_probability FROM ai_detections WHERE ai_probability >= ?1",
        )?;
        let rows = stmt.query_map([AI_VISIBLE_MIN_PROBABILITY as f64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f32>(2)?,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (track_id, verdict_str, prob) = row?;
            out.insert(track_id, (AiVerdict::from_db_str(&verdict_str), prob));
        }
        Ok(out)
    }

    /// Marks the given tracks as not AI-generated (`ai_probability = 0.0`, `LikelyHuman`)
    /// so they are hidden from the AI Detector view and skipped by incremental scans.
    pub fn ignore_ai_detections(&self, track_ids: &[i64]) -> Result<usize> {
        if track_ids.is_empty() {
            return Ok(0);
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut updated = 0usize;
        {
            let mut stmt = tx.prepare(
                "UPDATE ai_detections SET ai_probability = 0.0, verdict = ?1, tag_hint = NULL, evidence = ?2, analyzed_at = ?3 WHERE track_id = ?4",
            )?;
            for &id in track_ids {
                updated += stmt.execute(params![
                    AiVerdict::LikelyHuman.as_db_str(),
                    "Ignored by user (marked not AI)",
                    now,
                    id,
                ])?;
            }
        }
        tx.commit()?;
        Ok(updated)
    }

    pub fn list_playlists(&self) -> Result<Vec<PlaylistSummary>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT
                p.id,
                p.name,
                p.color_hex,
                COUNT(pi.id) AS track_count,
                COALESCE(SUM(COALESCE(t.duration_secs, 0.0)), 0.0) AS total_duration_secs,
                COALESCE(SUM(COALESCE(t.file_size, 0)), 0) AS total_bytes,
                p.created_at,
                p.updated_at
            FROM playlists p
            LEFT JOIN playlist_items pi ON pi.playlist_id = p.id
            LEFT JOIN tracks t ON t.id = pi.track_id
            GROUP BY p.id
            ORDER BY COALESCE(p.position, 2147483647) ASC, p.updated_at DESC, LOWER(p.name) ASC
            "#,
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PlaylistSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                color_hex: r.get(2)?,
                track_count: r.get::<_, i64>(3)?.max(0) as usize,
                total_duration_secs: r.get::<_, f64>(4)?.max(0.0),
                total_bytes: r.get::<_, i64>(5)?.max(0) as u64,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_playlist_tracks(&self, playlist_id: i64) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT t.*
            FROM playlist_items pi
            JOIN tracks t ON t.id = pi.track_id
            WHERE pi.playlist_id = ?1
            ORDER BY pi.position ASC, pi.id ASC
            "#,
        )?;
        let rows = stmt.query_map(params![playlist_id], row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_tracks_by_ids(&self, ids: &[i64]) -> Result<Vec<TrackRecord>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT * FROM tracks WHERE id = ?1")?;
        let mut out = Vec::with_capacity(ids.len());
        let mut seen = HashSet::with_capacity(ids.len());
        for &id in ids {
            if !seen.insert(id) {
                continue;
            }
            if let Some(track) = stmt.query_row(params![id], row_to_track).optional()? {
                out.push(track);
            }
        }
        Ok(out)
    }

    pub fn create_playlist(&self, name: &str, track_ids: &[i64]) -> Result<i64> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Playlist name cannot be empty");
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE playlists SET position = COALESCE(position, 0) + 1",
            [],
        )?;
        tx.execute(
            "INSERT INTO playlists (name, created_at, updated_at, position) VALUES (?1, ?2, ?3, 0)",
            params![trimmed, now, now],
        )
        .with_context(|| format!("A playlist named \"{trimmed}\" already exists"))?;
        let playlist_id = tx.last_insert_rowid();
        let mut pos = 0i64;
        let mut seen = HashSet::new();
        for &tid in track_ids {
            if !seen.insert(tid) {
                continue;
            }
            tx.execute(
                "INSERT INTO playlist_items (playlist_id, track_id, position, added_at) VALUES (?1, ?2, ?3, ?4)",
                params![playlist_id, tid, pos, now],
            )?;
            pos += 1;
        }
        tx.commit()?;
        Ok(playlist_id)
    }

    pub fn reorder_playlists(&self, ordered_playlist_ids: &[i64]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for (pos, &pid) in ordered_playlist_ids.iter().enumerate() {
            tx.execute(
                "UPDATE playlists SET position = ?1 WHERE id = ?2",
                params![pos as i64, pid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_playlist_items(&self, playlist_id: i64, track_ids: &[i64]) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM playlist_items WHERE playlist_id = ?1",
            params![playlist_id],
        )?;
        let mut pos = 0i64;
        let mut seen = HashSet::new();
        for &tid in track_ids {
            if !seen.insert(tid) {
                continue;
            }
            let inserted = tx.execute(
                "INSERT INTO playlist_items (playlist_id, track_id, position, added_at)
                 SELECT ?1, id, ?2, ?3 FROM tracks WHERE id = ?4",
                params![playlist_id, pos, now, tid],
            )?;
            if inserted > 0 {
                pos += 1;
            }
        }
        tx.execute(
            "UPDATE playlists SET updated_at = ?1 WHERE id = ?2",
            params![now, playlist_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_playlist_snapshot(&self, playlist_id: i64) -> Result<Option<PlaylistSnapshot>> {
        let conn = self.conn.lock().unwrap();
        let header: Option<PlaylistSnapshot> = conn
            .query_row(
                "SELECT name, color_hex, position, created_at, updated_at FROM playlists WHERE id = ?1",
                params![playlist_id],
                |r| {
                    Ok(PlaylistSnapshot {
                        id: playlist_id,
                        name: r.get(0)?,
                        color_hex: r.get(1)?,
                        position: r.get(2)?,
                        created_at: r.get(3)?,
                        updated_at: r.get(4)?,
                        track_ids: Vec::new(),
                    })
                },
            )
            .optional()?;
        let Some(mut snap) = header else {
            return Ok(None);
        };
        let mut stmt = conn.prepare(
            "SELECT track_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![playlist_id], |r| r.get::<_, i64>(0))?;
        for r in rows {
            snap.track_ids.push(r?);
        }
        Ok(Some(snap))
    }

    pub fn restore_playlist_snapshot(&self, snap: &PlaylistSnapshot) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        let mut target_name = snap.name.clone();
        let name_taken: i64 = tx.query_row(
            "SELECT COUNT(*) FROM playlists WHERE LOWER(name) = LOWER(?1)",
            params![target_name],
            |r| r.get(0),
        )?;
        if name_taken > 0 {
            let mut suffix = 2usize;
            loop {
                let candidate = if suffix == 2 {
                    format!("{} (Restored)", snap.name)
                } else {
                    format!("{} (Restored {suffix})", snap.name)
                };
                let exists: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM playlists WHERE LOWER(name) = LOWER(?1)",
                    params![candidate],
                    |r| r.get(0),
                )?;
                if exists == 0 {
                    target_name = candidate;
                    break;
                }
                suffix += 1;
            }
        }

        let id_taken: i64 = tx.query_row(
            "SELECT COUNT(*) FROM playlists WHERE id = ?1",
            params![snap.id],
            |r| r.get(0),
        )?;
        let restored_id = if id_taken == 0 {
            tx.execute(
                "INSERT INTO playlists (id, name, color_hex, created_at, updated_at, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    snap.id,
                    target_name,
                    snap.color_hex,
                    snap.created_at,
                    snap.updated_at,
                    snap.position,
                ],
            )?;
            snap.id
        } else {
            tx.execute(
                "INSERT INTO playlists (name, color_hex, created_at, updated_at, position)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    target_name,
                    snap.color_hex,
                    snap.created_at,
                    snap.updated_at,
                    snap.position,
                ],
            )?;
            tx.last_insert_rowid()
        };

        let mut pos = 0i64;
        let mut seen = HashSet::new();
        for &tid in &snap.track_ids {
            if !seen.insert(tid) {
                continue;
            }
            let inserted = tx.execute(
                "INSERT INTO playlist_items (playlist_id, track_id, position, added_at)
                 SELECT ?1, id, ?2, ?3 FROM tracks WHERE id = ?4",
                params![restored_id, pos, now, tid],
            )?;
            if inserted > 0 {
                pos += 1;
            }
        }
        tx.commit()?;
        Ok(restored_id)
    }

    pub fn append_tracks_to_playlist(
        &self,
        playlist_id: i64,
        track_ids: &[i64],
    ) -> Result<(usize, usize)> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut existing: HashSet<i64> = HashSet::new();
        {
            let mut stmt =
                tx.prepare("SELECT track_id FROM playlist_items WHERE playlist_id = ?1")?;
            let rows = stmt.query_map(params![playlist_id], |r| r.get::<_, i64>(0))?;
            for row in rows {
                existing.insert(row?);
            }
        }
        let max_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) FROM playlist_items WHERE playlist_id = ?1",
            params![playlist_id],
            |r| r.get(0),
        )?;
        let mut next_pos = max_pos + 1;
        let mut added = 0usize;
        let mut skipped = 0usize;
        for &tid in track_ids {
            if existing.insert(tid) {
                tx.execute(
                    "INSERT INTO playlist_items (playlist_id, track_id, position, added_at) VALUES (?1, ?2, ?3, ?4)",
                    params![playlist_id, tid, next_pos, now],
                )?;
                next_pos += 1;
                added += 1;
            } else {
                skipped += 1;
            }
        }
        if added > 0 {
            tx.execute(
                "UPDATE playlists SET updated_at = ?1 WHERE id = ?2",
                params![now, playlist_id],
            )?;
        }
        tx.commit()?;
        Ok((added, skipped))
    }

    pub fn rename_playlist(&self, playlist_id: i64, new_name: &str) -> Result<()> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Playlist name cannot be empty");
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE playlists SET name = ?1, updated_at = ?2 WHERE id = ?3",
            params![trimmed, now, playlist_id],
        )
        .with_context(|| format!("A playlist named \"{trimmed}\" already exists"))?;
        Ok(())
    }

    pub fn set_playlist_color(&self, playlist_id: i64, color_hex: Option<&str>) -> Result<()> {
        let cleaned = color_hex
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE playlists SET color_hex = ?1 WHERE id = ?2",
            params![cleaned, playlist_id],
        )?;
        Ok(())
    }

    pub fn remove_tracks_from_playlist(
        &self,
        playlist_id: i64,
        track_ids: &[i64],
    ) -> Result<usize> {
        if track_ids.is_empty() {
            return Ok(0);
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut removed = 0usize;
        {
            let mut del = tx.prepare(
                "DELETE FROM playlist_items WHERE playlist_id = ?1 AND track_id = ?2",
            )?;
            for &tid in track_ids {
                removed += del.execute(params![playlist_id, tid])?;
            }
        }
        if removed > 0 {
            tx.execute(
                "UPDATE playlists SET updated_at = ?1 WHERE id = ?2",
                params![now, playlist_id],
            )?;
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn delete_playlist(&self, playlist_id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])?;
        Ok(())
    }

    pub fn sonic_feature_stamps(&self) -> Result<SonicStampMap> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT track_id, file_mtime, analyzer_version, used_neural_fusion FROM track_sonic_features",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, i64>(2)? as u32,
                r.get::<_, i64>(3)? != 0,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, mtime, ver, neural) = row?;
            out.insert(id, (mtime, ver, neural));
        }
        Ok(out)
    }

    pub fn upsert_sonic_feature(
        &self,
        track_id: i64,
        file_mtime: Option<i64>,
        analyzer_version: u32,
        features: &SonicFeatures,
        galaxy_x: f32,
        galaxy_y: f32,
    ) -> Result<()> {
        let features_json = serde_json::to_string(features)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO track_sonic_features (
                track_id, file_mtime, analyzer_version, used_neural_fusion,
                features_json, galaxy_x, galaxy_y, analyzed_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(track_id) DO UPDATE SET
                file_mtime = excluded.file_mtime,
                analyzer_version = excluded.analyzer_version,
                used_neural_fusion = excluded.used_neural_fusion,
                features_json = excluded.features_json,
                galaxy_x = excluded.galaxy_x,
                galaxy_y = excluded.galaxy_y,
                analyzed_at = excluded.analyzed_at
            "#,
            params![
                track_id,
                file_mtime,
                analyzer_version as i64,
                i32::from(features.used_neural_fusion),
                features_json,
                galaxy_x as f64,
                galaxy_y as f64,
                now,
            ],
        )?;
        Ok(())
    }

    pub fn update_sonic_map_layout(&self, coords: &[(i64, f32, f32)]) -> Result<()> {
        if coords.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE track_sonic_features SET galaxy_x = ?1, galaxy_y = ?2 WHERE track_id = ?3",
            )?;
            for &(track_id, x, y) in coords {
                stmt.execute(params![x as f64, y as f64, track_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_all_tracks_for_sonic_map(&self, hide_loops: bool) -> Result<Vec<TrackRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from("SELECT * FROM tracks WHERE 1=1");
        if hide_loops {
            sql.push_str(EXCLUDE_LOOPS_SQL);
        }
        sql.push_str(" ORDER BY id ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_track)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn count_sonic_map_coverage(&self, hide_loops: bool) -> Result<(usize, usize)> {
        let conn = self.conn.lock().unwrap();
        let mut total_sql = String::from("SELECT COUNT(*) FROM tracks WHERE 1=1");
        if hide_loops {
            total_sql.push_str(EXCLUDE_LOOPS_SQL);
        }
        let total: i64 = conn.query_row(&total_sql, [], |r| r.get(0))?;

        let mut mapped_sql = String::from(
            "SELECT COUNT(*) FROM track_sonic_features s JOIN tracks t ON t.id = s.track_id WHERE 1=1",
        );
        if hide_loops {
            mapped_sql.push_str(
                " AND LOWER(t.genre) != 'loops' AND LOWER(REPLACE(t.file_path, '/', '\\')) NOT LIKE '%\\loops\\%'",
            );
        }
        let mapped: i64 = conn.query_row(&mapped_sql, [], |r| r.get(0))?;
        Ok((mapped.max(0) as usize, total.max(0) as usize))
    }

    pub fn list_sonic_map_points(&self, hide_loops: bool) -> Result<Vec<SonicMapPoint>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from(
            r#"
            SELECT t.id, t.file_path, t.file_name, t.artist, t.title, t.genre,
                   t.bpm, t.musical_key, t.duration_secs, t.file_mtime,
                   s.features_json, s.galaxy_x, s.galaxy_y, s.analyzer_version
            FROM track_sonic_features s
            JOIN tracks t ON t.id = s.track_id
            WHERE 1=1
            "#,
        );
        if hide_loops {
            sql.push_str(
                " AND LOWER(t.genre) != 'loops' AND LOWER(REPLACE(t.file_path, '/', '\\')) NOT LIKE '%\\loops\\%'",
            );
        }
        sql.push_str(" ORDER BY t.id ASC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            let features_json: String = r.get(10)?;
            let features: SonicFeatures =
                serde_json::from_str(&features_json).unwrap_or_default();
            let tag_bpm: Option<f64> = r.get(6)?;
            let tag_key: Option<String> = r.get(7)?;
            let bpm = tag_bpm.or_else(|| features.estimated_bpm.map(|b| b as f64));
            let musical_key = tag_key
                .filter(|s| !s.trim().is_empty())
                .or_else(|| features.estimated_key.clone());

            Ok(SonicMapPoint {
                track_id: r.get(0)?,
                file_path: r.get(1)?,
                file_name: r.get(2)?,
                artist: r.get(3)?,
                title: r.get(4)?,
                genre: r.get(5)?,
                bpm,
                musical_key,
                duration_secs: r.get(8)?,
                features,
                galaxy_x: r.get::<_, f64>(11)? as f32,
                galaxy_y: r.get::<_, f64>(12)? as f32,
                file_mtime: r.get(9)?,
                analyzer_version: r.get::<_, i64>(13)? as u32,
            })
        })?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

fn row_to_track(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrackRecord> {
    let status_str: String = r.get("status")?;
    Ok(TrackRecord {
        id: r.get("id")?,
        file_path: r.get("file_path")?,
        original_path: r.get("original_path")?,
        source_zip: r.get("source_zip")?,
        file_name: r.get("file_name")?,
        extension: r.get("extension")?,
        file_size: r.get::<_, i64>("file_size")? as u64,
        blake3_hash: r.get("blake3_hash")?,
        genre: r.get("genre")?,
        genre_source: r.get("genre_source")?,
        raw_tag_genre: r.get("raw_tag_genre")?,
        artist: r.get("artist")?,
        title: r.get("title")?,
        album: r.get("album")?,
        bpm: r.get("bpm")?,
        duration_secs: r.get("duration_secs")?,
        comment: r.get("comment").unwrap_or(None),
        musical_key: r.get("musical_key").unwrap_or(None),
        file_mtime: r.get("file_mtime").unwrap_or(None),
        bitrate_kbps: r
            .get::<_, Option<i64>>("bitrate_kbps")
            .unwrap_or(None)
            .map(|v| v.max(0) as u32),
        sample_rate_hz: r
            .get::<_, Option<i64>>("sample_rate_hz")
            .unwrap_or(None)
            .map(|v| v.max(0) as u32),
        audio_fp: r.get("audio_fp").unwrap_or(None),
        status: TrackStatus::from_db_str(&status_str),
        duplicate_of_path: r.get("duplicate_of_path")?,
        dupe_reason: r.get("dupe_reason").unwrap_or(None),
        processed_at: r.get("processed_at")?,
        batch_id: r.get("batch_id")?,
    })
}

pub fn file_mtime_epoch(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

fn row_to_pending_zip(r: &rusqlite::Row<'_>) -> rusqlite::Result<PendingZipRecord> {
    let non_audio_json: String = r.get(6)?;
    let dests_json: String = r.get(7)?;
    let status_str: String = r.get(8)?;
    Ok(PendingZipRecord {
        id: r.get(0)?,
        zip_path: r.get(1)?,
        zip_size: r.get::<_, i64>(2)? as u64,
        zip_mtime: r.get(3)?,
        extracted_count: r.get::<_, i64>(4)? as usize,
        verified_count: r.get::<_, i64>(5)? as usize,
        non_audio_files: serde_json::from_str(&non_audio_json).unwrap_or_default(),
        extracted_destinations: serde_json::from_str(&dests_json).unwrap_or_default(),
        status: ZipCleanupStatus::from_db_str(&status_str),
        created_at: r.get(9)?,
        resolved_at: r.get(10)?,
    })
}

pub fn normalize_zip_entry_key(entry_path: &str) -> String {
    entry_path.replace('\\', "/").to_ascii_lowercase()
}

fn normalize_maybe_moved_path(path: &Path) -> String {
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur: Option<&Path> = Some(path);
    while let Some(p) = cur {
        if p.exists() {
            if let Ok(canon) = fs::canonicalize(p) {
                let mut rebuilt = canon;
                for part in missing_tail.iter().rev() {
                    rebuilt.push(part);
                }
                return normalize_path_str(&rebuilt.to_string_lossy());
            }
            break;
        }
        let Some(name) = p.file_name() else {
            break;
        };
        missing_tail.push(name.to_os_string());
        cur = p.parent();
    }
    normalize_path_str(&path.to_string_lossy())
}

fn path_is_under(norm_child: &str, norm_root: &str) -> bool {
    if norm_child == norm_root {
        return true;
    }
    if !norm_child.starts_with(norm_root) {
        return false;
    }
    if norm_root.ends_with('\\') || norm_root.ends_with('/') {
        return true;
    }
    matches!(
        norm_child.as_bytes().get(norm_root.len()),
        Some(b'\\') | Some(b'/')
    )
}

/// Guards against wiping database entries when an external drive or network share
/// is temporarily unplugged by confirming the volume/root exists before pruning.
fn parent_root_accessible(path: &Path) -> bool {
    let mut root = PathBuf::new();
    let mut has_prefix = false;
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => {
                has_prefix = true;
                root.push(p.as_os_str());
            }
            Component::RootDir => {
                root.push(comp.as_os_str());
                break;
            }
            _ => break,
        }
    }
    if has_prefix {
        root.exists()
    } else {
        true
    }
}
