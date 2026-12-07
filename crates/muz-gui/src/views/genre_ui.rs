use std::collections::BTreeMap;

use egui::Color32;
use muz_core::{normalize_genre_key, AppConfig, GenreCount, GenreFamilyRule};

use crate::theme::palette;

/// Returns a stable theme-aware accent color for a genre name.
pub fn genre_color(genre: &str) -> Color32 {
    let p = palette();
    let lower = genre.trim().to_ascii_lowercase();
    if lower == "unknown" {
        return p.accent_amber;
    }
    if lower == "dupes" {
        return p.accent_purple;
    }
    if lower == "ai_generated" {
        return p.accent_red;
    }
    let mut hash: u32 = 2166136261;
    for b in lower.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    p.genre_palette[(hash as usize) % p.genre_palette.len()]
}

/// Checks if a normalized genre string matches a user/default keyword rule without false substring hits.
pub fn genre_matches_keyword(norm_genre: &str, raw_keyword: &str) -> bool {
    let norm_kw = normalize_genre_key(raw_keyword);
    if norm_kw.is_empty() || norm_genre.is_empty() {
        return false;
    }
    let g_tokens: Vec<&str> = norm_genre.split_whitespace().collect();
    let k_tokens: Vec<&str> = norm_kw.split_whitespace().collect();
    if g_tokens.is_empty() || k_tokens.is_empty() {
        return false;
    }

    if k_tokens.len() > 1 {
        return g_tokens
            .windows(k_tokens.len())
            .any(|win| win == k_tokens.as_slice());
    }

    let kw = k_tokens[0];
    g_tokens.iter().any(|&tok| {
        if tok == kw {
            return true;
        }
        if matches!(kw, "dub" | "psy" | "tech") && tok.starts_with(kw) {
            return true;
        }
        if kw == "electro" && tok == "electronica" {
            return false;
        }
        kw.len() >= 4 && tok.contains(kw)
    })
}

pub fn genre_family_from_rules(
    genre: &str,
    families: &[GenreFamilyRule],
    overrides: &BTreeMap<String, String>,
) -> String {
    let raw_lower = genre.trim().to_ascii_lowercase();
    if raw_lower.is_empty()
        || raw_lower == "unknown"
        || raw_lower == "dupes"
        || raw_lower == "ai_generated"
        || raw_lower == "loops"
    {
        return "Special / Holding".to_string();
    }

    let norm = normalize_genre_key(genre);
    if let Some(over) = overrides.get(&norm) {
        let trimmed = over.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    for rule in families {
        if rule
            .keywords
            .iter()
            .any(|kw| genre_matches_keyword(&norm, kw))
        {
            return rule.name.clone();
        }
    }

    "Other".to_string()
}

/// Maps a flat disk genre folder name into a virtual UI Genre Family using configured rules & overrides.
pub fn genre_family_for_config(genre: &str, config: &AppConfig) -> String {
    genre_family_from_rules(genre, &config.genre_families, &config.genre_family_overrides)
}

/// Groups flat genre counts into virtual UI families sorted by total tracks descending,
/// keeping `"Other"` (and `"Special / Holding"`) pinned at the bottom.
pub fn group_genres_by_family(
    genres: &[GenreCount],
    config: &AppConfig,
) -> Vec<(String, usize, Vec<GenreCount>)> {
    let mut map: BTreeMap<String, Vec<GenreCount>> = BTreeMap::new();
    for gc in genres {
        let fam = genre_family_for_config(&gc.genre, config);
        map.entry(fam).or_default().push(gc.clone());
    }

    let mut out: Vec<(String, usize, Vec<GenreCount>)> = map
        .into_iter()
        .map(|(fam, mut items)| {
            items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.genre.cmp(&b.genre)));
            let total: usize = items.iter().map(|i| i.count).sum();
            (fam, total, items)
        })
        .collect();

    fn family_bucket_tier(name: &str) -> u8 {
        if name.eq_ignore_ascii_case("Other") {
            1
        } else if name.eq_ignore_ascii_case("Special / Holding") {
            2
        } else {
            0
        }
    }

    out.sort_by(|a, b| {
        family_bucket_tier(&a.0)
            .cmp(&family_bucket_tier(&b.0))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genre_color_is_deterministic_and_palette_bounded() {
        let c1 = genre_color("Tech House");
        let c2 = genre_color("tech house");
        assert_eq!(c1, c2);
        assert!(palette().genre_palette.contains(&c1));
    }

    #[test]
    fn smart_genre_family_matching_places_tech_dub_and_house_variants_correctly() {
        let mut cfg = AppConfig::default();

        // Techno family catches Minimal / Deep Tech, Minimal Deep Tech, Deep Tech, Latin Tech, Dub Techno
        for g in [
            "Minimal / Deep Tech",
            "Minimal Deep Tech",
            "Deep Tech",
            "Latin Tech",
            "Dub Techno",
            "Hard Techno",
            "Minimal",
        ] {
            assert_eq!(
                genre_family_for_config(g, &cfg),
                "Techno",
                "Expected '{g}' in Techno"
            );
        }

        // House family beats Techno for Tech House / Latin House / Acid House
        for g in ["Tech House", "Latin House", "Acid House", "Deep House"] {
            assert_eq!(
                genre_family_for_config(g, &cfg),
                "House",
                "Expected '{g}' in House"
            );
        }

        // Dub family catches Dub, Dubstep, Deepstep, Riddim, Deep Dubstep, Reggae
        for g in ["Dub", "Dubstep", "Deepstep", "Deep Dubstep", "Riddim", "Reggae"] {
            assert_eq!(
                genre_family_for_config(g, &cfg),
                "Dub",
                "Expected '{g}' in Dub"
            );
        }

        // Electronica stays in Pop & Electronic instead of false-matching "electro"
        assert_eq!(genre_family_for_config("Electronica", &cfg), "Pop & Electronic");

        // User override takes top precedence regardless of punctuation variants
        cfg.set_genre_family_override("Latin Tech", "House");
        assert_eq!(genre_family_for_config("Latin Tech", &cfg), "House");
        assert_eq!(genre_family_for_config("latin / tech", &cfg), "House");
    }

    #[test]
    fn group_genres_by_family_pins_other_last_and_sorts_counts() {
        let cfg = AppConfig::default();
        let counts = vec![
            GenreCount {
                genre: "Custom Oddity".into(),
                count: 500,
            },
            GenreCount {
                genre: "Tech House".into(),
                count: 50,
            },
            GenreCount {
                genre: "Deep House".into(),
                count: 20,
            },
            GenreCount {
                genre: "Minimal / Deep Tech".into(),
                count: 40,
            },
            GenreCount {
                genre: "Minimal Deep Tech".into(),
                count: 15,
            },
            GenreCount {
                genre: "Deepstep".into(),
                count: 30,
            },
        ];

        let grouped = group_genres_by_family(&counts, &cfg);
        assert_eq!(grouped[0].0, "House");
        assert_eq!(grouped[0].1, 70);
        assert_eq!(grouped[0].2.len(), 2);

        assert_eq!(grouped[1].0, "Techno");
        assert_eq!(grouped[1].1, 55);

        assert_eq!(grouped[2].0, "Dub");
        assert_eq!(grouped[2].1, 30);

        assert_eq!(grouped.last().unwrap().0, "Other");
        assert_eq!(grouped.last().unwrap().1, 500);
    }
}
