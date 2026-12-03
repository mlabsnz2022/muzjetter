use std::path::Path;

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, TagType};
use serde::{Deserialize, Serialize};

use crate::genre::GenreEngine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GenreSource {
    Id3Tag,
    RiffInfo,
    TagComment,
    Filename,
    ParentFolder,
    ZipName,
    Unknown,
}

impl GenreSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Id3Tag => "ID3 Tag",
            Self::RiffInfo => "RIFF INFO",
            Self::TagComment => "Tag Comment",
            Self::Filename => "Filename",
            Self::ParentFolder => "Parent Folder",
            Self::ZipName => "ZIP Name",
            Self::Unknown => "Unknown",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "ID3 Tag" => Self::Id3Tag,
            "RIFF INFO" => Self::RiffInfo,
            "Tag Comment" => Self::TagComment,
            "Filename" => Self::Filename,
            "Parent Folder" => Self::ParentFolder,
            "ZIP Name" => Self::ZipName,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrackMetadata {
    pub artist: Option<String>,
    pub title: Option<String>,
    pub album: Option<String>,
    pub raw_genre: Option<String>,
    pub resolved_genre: Option<String>,
    pub genre_source: Option<GenreSource>,
    pub bpm: Option<f64>,
    pub duration_secs: Option<f64>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
}

/// Optional contextual hints when scanning extracted ZIP entries or nested folders.
#[derive(Debug, Clone, Default)]
pub struct MetadataHints<'a> {
    pub display_filename: Option<&'a str>,
    pub parent_folder_name: Option<&'a str>,
    pub zip_name: Option<&'a str>,
}

/// Reads ID3 / RIFF INFO / APEv2 tags and falls back through filename, parent folder, and ZIP name.
pub fn extract_metadata(
    path: &Path,
    genre_engine: &GenreEngine,
    hints: MetadataHints<'_>,
) -> TrackMetadata {
    let mut meta = TrackMetadata::default();
    let mut comment_candidates: Vec<String> = Vec::new();
    let mut tag_genre_candidates: Vec<(String, GenreSource)> = Vec::new();

    if let Ok(probe) = Probe::open(path) {
        if let Ok(tagged_file) = probe.read() {
            let props = tagged_file.properties();
            let secs = props.duration().as_secs_f64();
            if secs > 0.0 {
                meta.duration_secs = Some(secs);
            }
            meta.bitrate_kbps = props.audio_bitrate();
            meta.sample_rate_hz = props.sample_rate();

            // Inspect primary tag first, then all remaining tags (e.g. WAV with both RIFF INFO & ID3v2)
            let mut tags: Vec<&lofty::tag::Tag> = Vec::new();
            if let Some(primary) = tagged_file.primary_tag() {
                tags.push(primary);
            }
            for t in tagged_file.tags() {
                if !tags.iter().any(|existing| std::ptr::eq(*existing, t)) {
                    tags.push(t);
                }
            }

            for tag in tags {
                if meta.artist.is_none() {
                    meta.artist = clean_opt(tag.artist().as_deref());
                }
                if meta.title.is_none() {
                    meta.title = clean_opt(tag.title().as_deref());
                }
                if meta.album.is_none() {
                    meta.album = clean_opt(tag.album().as_deref());
                }
                if meta.bpm.is_none() {
                    if let Some(bpm_str) = tag
                        .get_string(&ItemKey::Bpm)
                        .or_else(|| tag.get_string(&ItemKey::IntegerBpm))
                    {
                        if let Ok(bpm) = bpm_str.trim().parse::<f64>() {
                            if bpm > 0.0 {
                                meta.bpm = Some(bpm);
                            }
                        }
                    }
                }

                let source = match tag.tag_type() {
                    TagType::RiffInfo => GenreSource::RiffInfo,
                    _ => GenreSource::Id3Tag,
                };

                if let Some(g) = clean_opt(tag.genre().as_deref()) {
                    if meta.raw_genre.is_none() {
                        meta.raw_genre = Some(g.clone());
                    }
                    tag_genre_candidates.push((g, source));
                }

                // Collect comments / grouping / content group for fallback if genre tag is absent
                for key in [
                    ItemKey::Comment,
                    ItemKey::ContentGroup,
                    ItemKey::Description,
                    ItemKey::InitialKey,
                ] {
                    if let Some(val) = tag.get_string(&key) {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() {
                            comment_candidates.push(trimmed.to_string());
                        }
                    }
                }
            }
        }
    }

    // Tier 1: Explicit embedded tag genre
    for (raw, source) in &tag_genre_candidates {
        if let Some(resolved) = genre_engine.resolve_tag_genre(raw) {
            meta.resolved_genre = Some(resolved);
            meta.genre_source = Some(*source);
            return meta;
        }
    }

    // Tier 2: Tag comments / grouping
    for comment in &comment_candidates {
        if let Some(resolved) = genre_engine.extract_from_text(comment) {
            meta.resolved_genre = Some(resolved);
            meta.genre_source = Some(GenreSource::TagComment);
            return meta;
        }
    }

    // Tier 3: Filename (preferring original/entry filename hint over staged temp UUID)
    let filename_stem = hints
        .display_filename
        .and_then(|name| Path::new(name).file_stem())
        .or_else(|| path.file_stem())
        .and_then(|s| s.to_str());

    if let Some(stem) = filename_stem {
        if let Some(resolved) = genre_engine.extract_from_text(stem) {
            meta.resolved_genre = Some(resolved);
            meta.genre_source = Some(GenreSource::Filename);
            return meta;
        }
    }

    // Tier 4: Parent subfolder name
    let parent_name = hints.parent_folder_name.or_else(|| {
        path.parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
    });
    if let Some(folder) = parent_name {
        if let Some(resolved) = genre_engine.extract_from_text(folder) {
            meta.resolved_genre = Some(resolved);
            meta.genre_source = Some(GenreSource::ParentFolder);
            return meta;
        }
    }

    // Tier 5: Enclosing ZIP archive name
    if let Some(zip_name) = hints.zip_name {
        let zip_stem = Path::new(zip_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(zip_name);
        if let Some(resolved) = genre_engine.extract_from_text(zip_stem) {
            meta.resolved_genre = Some(resolved);
            meta.genre_source = Some(GenreSource::ZipName);
            return meta;
        }
    }

    meta.genre_source = Some(GenreSource::Unknown);
    meta
}

fn clean_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToString::to_string)
}
