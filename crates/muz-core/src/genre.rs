use std::collections::BTreeMap;

use regex::Regex;

/// Built-in canonical genre dictionary (~65 genres).
/// Sorted longest-first during matching so specific subgenres win over broad ones.
pub const CANONICAL_GENRES: &[&str] = &[
    // Electronic & DJ subgenres
    "Drum & Bass",
    "Melodic Techno",
    "Progressive House",
    "Organic House",
    "Tropical House",
    "Future House",
    "Tech House",
    "Deep House",
    "Bass House",
    "Afro House",
    "Acid House",
    "Electro House",
    "Minimal Techno",
    "Acid Techno",
    "Hard Techno",
    "Industrial Techno",
    "Future Bass",
    "UK Garage",
    "Liquid Funk",
    "Neurofunk",
    "Jump Up",
    "Halftime",
    "Psytrance",
    "Progressive Trance",
    "Uplifting Trance",
    "Hardstyle",
    "Hardcore",
    "Breakbeat",
    "Breaks",
    "Dubstep",
    "Riddim",
    "Electro",
    "Synthwave",
    "Vaporwave",
    "Chillwave",
    "Downtempo",
    "Ambient",
    "Chillout",
    "Lo-Fi",
    "Trip-Hop",
    "Techno",
    "House",
    "Trance",
    "Jungle",
    "Garage",
    "Grime",
    "Footwork",
    "Juke",
    "IDM",
    "EBM",
    "EDM",
    "Bass",
    // Mainstream / Live / Acoustic
    "Hip-Hop",
    "Trap",
    "R&B",
    "Soul",
    "Funk",
    "Disco",
    "Nu-Disco",
    "Pop",
    "Synthpop",
    "Indie Pop",
    "Indie Rock",
    "Alternative Rock",
    "Classic Rock",
    "Hard Rock",
    "Punk Rock",
    "Post-Punk",
    "Metal",
    "Rock",
    "Jazz",
    "Blues",
    "Reggae",
    "Dub",
    "Dancehall",
    "Afrobeats",
    "Latin",
    "Reggaeton",
    "Classical",
    "Soundtrack",
    "Acoustic",
    "Folk",
    "Country",
    "Gospel",
    "World",
];

/// Generic / placeholder genre strings that shouldn't beat a specific subgenre.
const GENERIC_FILLERS: &[&str] = &[
    "electronic",
    "electronica",
    "dance",
    "club",
    "music",
    "audio",
    "other",
    "unknown",
    "none",
    "genre",
    "misc",
    "miscellaneous",
    "general",
    "untitled",
    "various",
    "n/a",
    "na",
    "default",
];

/// Standard ID3v1 genre table (indices 0..=191, matching Winamp extensions).
const ID3V1_GENRES: &[&str] = &[
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "Alternative Rock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native US",
    "Cabaret",
    "New Wave",
    "Psychedelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
    "Folk",
    "Folk-Rock",
    "National Folk",
    "Swing",
    "Fast Fusion",
    "Bebop",
    "Latin",
    "Revival",
    "Celtic",
    "Bluegrass",
    "Avantgarde",
    "Gothic Rock",
    "Progressive Rock",
    "Psychedelic Rock",
    "Symphonic Rock",
    "Slow Rock",
    "Big Band",
    "Chorus",
    "Easy Listening",
    "Acoustic",
    "Humour",
    "Speech",
    "Chanson",
    "Opera",
    "Chamber Music",
    "Sonata",
    "Symphony",
    "Booty Bass",
    "Primus",
    "Porn Groove",
    "Satire",
    "Slow Jam",
    "Club",
    "Tango",
    "Samba",
    "Folklore",
    "Ballad",
    "Power Ballad",
    "Rhythmic Soul",
    "Freestyle",
    "Duet",
    "Punk Rock",
    "Drum Solo",
    "A Cappella",
    "Euro-House",
    "Dance Hall",
    "Goa",
    "Drum & Bass",
    "Club-House",
    "Hardcore",
    "Terror",
    "Indie",
    "BritPop",
    "Negerpunk",
    "Polsk Punk",
    "Beat",
    "Christian Gangsta Rap",
    "Heavy Metal",
    "Black Metal",
    "Crossover",
    "Contemporary Christian",
    "Christian Rock",
    "Merengue",
    "Salsa",
    "Thrash Metal",
    "Anime",
    "JPop",
    "Synthpop",
    "Abstract",
    "Art Rock",
    "Baroque",
    "Bhangra",
    "Big Beat",
    "Breakbeat",
    "Chillout",
    "Downtempo",
    "Dub",
    "EBM",
    "Eclectic",
    "Electro",
    "Electroclash",
    "Emo",
    "Experimental",
    "Garage",
    "Global",
    "IDM",
    "Illbient",
    "Industro-Goth",
    "Jam Band",
    "Krautrock",
    "Leftfield",
    "Lounge",
    "Math Rock",
    "New Romantic",
    "Nu-Breakz",
    "Post-Punk",
    "Post-Rock",
    "Psytrance",
    "Shoegaze",
    "Space Rock",
    "Trop Rock",
    "World Music",
    "Neoclassical",
    "Audiobook",
    "Audio Theatre",
    "Neue Deutsche Welle",
    "Podcast",
    "Indie Rock",
    "G-Funk",
    "Dubstep",
    "Garage Rock",
    "Psybient",
];

#[derive(Debug, Clone)]
struct PatternEntry {
    canonical: String,
    regex: Regex,
}

/// Genre canonicalization, matching, and Windows folder sanitization engine.
#[derive(Debug, Clone)]
pub struct GenreEngine {
    aliases: BTreeMap<String, String>,
    patterns: Vec<PatternEntry>,
}

impl GenreEngine {
    pub fn new(user_aliases: &BTreeMap<String, String>) -> Self {
        let mut aliases = BTreeMap::new();
        for (k, v) in user_aliases {
            let key = k.trim().to_lowercase();
            let val = sanitize_windows_folder_name(v);
            if !key.is_empty() && !val.is_empty() {
                aliases.insert(key, val);
            }
        }

        // Build compiled patterns from canonical genres + alias keys, longest first.
        let mut candidates: Vec<(String, String)> = Vec::new();
        for g in CANONICAL_GENRES {
            candidates.push((g.to_lowercase(), (*g).to_string()));
        }
        for (alias_key, target) in &aliases {
            candidates.push((alias_key.clone(), target.clone()));
        }

        // Deduplicate by needle, keeping longer/more specific patterns first.
        candidates.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        candidates.dedup_by(|a, b| a.0 == b.0);

        let mut patterns = Vec::with_capacity(candidates.len());
        for (needle, canonical) in candidates {
            let escaped = regex::escape(&needle);
            // Allow word boundaries or separators around genre tokens (including `_`, `[`, `(`, `-`, space).
            let pat = format!(r"(?i)(?:^|[^a-z0-9]){escaped}(?:$|[^a-z0-9])");
            if let Ok(regex) = Regex::new(&pat) {
                patterns.push(PatternEntry {
                    canonical,
                    regex,
                });
            }
        }

        Self { aliases, patterns }
    }

    /// Resolves a raw embedded tag value (e.g. from ID3v2 TCON or RIFF IGNR) into a clean folder name.
    pub fn resolve_tag_genre(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        // Handle ID3v1 numeric notation like "(18)" or "18" or "(127)Drum & Bass"
        let expanded = expand_id3v1_codes(trimmed);

        // Split multi-genre strings on `;`, `,`, `|`, or `/` (taking care not to split `R&B` or `Drum & Bass`,
        // though `/` could appear in `Hip-Hop / Rap` or `Drum/Bass`).
        let parts: Vec<String> = expanded
            .split([';', ',', '|', '/'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| self.normalize_single_token(s))
            .filter(|s| !s.is_empty())
            .collect();

        if parts.is_empty() {
            return None;
        }

        // Prefer non-generic genres over generic fillers like "Electronic", "Other", "Unknown".
        for part in &parts {
            if !is_generic_filler(part) {
                return Some(sanitize_windows_folder_name(part));
            }
        }

        // If all parts were generic: keep meaningful broad tags like "Electronic" or "Dance",
        // but return None for pure placeholders like "Unknown", "Other", "None", "Misc".
        let first = &parts[0];
        if is_pure_unknown_placeholder(first) {
            None
        } else {
            Some(sanitize_windows_folder_name(first))
        }
    }

    /// Extracts a known genre from free-form text (filename, tag comment, folder name, or ZIP name).
    pub fn extract_from_text(&self, text: &str) -> Option<String> {
        if text.trim().is_empty() {
            return None;
        }
        // Normalize underscores/dots to spaces for cleaner token boundaries while keeping `&` and `-`.
        let normalized = text.replace(['_', '.'], " ");

        // Patterns are pre-sorted longest-first so "Melodic Techno" beats "Techno", "Drum & Bass" beats "Bass".
        let mut best: Option<&PatternEntry> = None;
        for entry in &self.patterns {
            if entry.regex.is_match(&normalized) {
                best = Some(entry);
                break;
            }
        }

        best.map(|e| sanitize_windows_folder_name(&e.canonical))
    }

    fn normalize_single_token(&self, token: &str) -> String {
        let cleaned = token.trim();
        let lower = cleaned.to_lowercase();

        if let Some(mapped) = self.aliases.get(&lower) {
            return mapped.clone();
        }

        // Match canonical genre case-insensitively
        for g in CANONICAL_GENRES {
            if g.eq_ignore_ascii_case(cleaned) {
                return (*g).to_string();
            }
        }

        // Otherwise return title-cased / sanitized original tag value so custom genres like "Vaporwave"
        // or "Synthpop" or "Chiptune" preserve their distinct genre folder!
        sanitize_windows_folder_name(cleaned)
    }

    /// Returns all canonical + alias target genres for UI dropdowns/autocomplete.
    pub fn known_genres(&self) -> Vec<String> {
        let mut set: std::collections::BTreeSet<String> = CANONICAL_GENRES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        for v in self.aliases.values() {
            if !v.is_empty() {
                set.insert(v.clone());
            }
        }
        set.into_iter().collect()
    }
}

fn expand_id3v1_codes(raw: &str) -> String {
    // Pure integer like "18"
    if let Ok(idx) = raw.parse::<usize>() {
        if let Some(name) = ID3V1_GENRES.get(idx) {
            return (*name).to_string();
        }
    }

    // "(18)" or "(18)Techno" or "(127)"
    if let Ok(re) = Regex::new(r"\((\d{1,3})\)") {
        let replaced = re.replace_all(raw, |caps: &regex::Captures| {
            if let Ok(idx) = caps[1].parse::<usize>() {
                if let Some(name) = ID3V1_GENRES.get(idx) {
                    return format!("{name};");
                }
            }
            String::new()
        });
        let trimmed = replaced.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    raw.to_string()
}

fn is_generic_filler(genre: &str) -> bool {
    let lower = genre.trim().to_lowercase();
    GENERIC_FILLERS.iter().any(|g| *g == lower)
}

fn is_pure_unknown_placeholder(genre: &str) -> bool {
    let lower = genre.trim().to_lowercase();
    matches!(
        lower.as_str(),
        "other" | "unknown" | "none" | "genre" | "misc" | "miscellaneous" | "general" | "untitled" | "various" | "n/a" | "na" | "default"
    )
}

/// Sanitizes a genre string so it is always a valid, safe single Windows folder name.
pub fn sanitize_windows_folder_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_was_space = false;

    for ch in name.trim().chars() {
        let mapped = match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => ' ',
            c => c,
        };
        if mapped.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(mapped);
            last_was_space = false;
        }
    }

    let trimmed = out.trim().trim_end_matches('.').trim().to_string();
    if trimmed.is_empty() {
        return String::new();
    }

    // Guard reserved Windows device names (CON, PRN, AUX, NUL, COM1..9, LPT1..9)
    let upper = trimmed.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved {
        format!("{trimmed}_Genre")
    } else {
        trimmed
    }
}
