use std::collections::BTreeMap;

use egui::Color32;
use muz_core::GenreCount;

const GENRE_PALETTE: [Color32; 8] = [
    Color32::from_rgb(34, 211, 238),  // Cyan
    Color32::from_rgb(52, 211, 153),  // Emerald
    Color32::from_rgb(167, 139, 250), // Purple
    Color32::from_rgb(251, 191, 36),  // Amber
    Color32::from_rgb(251, 113, 133), // Coral
    Color32::from_rgb(56, 189, 248),  // Sky
    Color32::from_rgb(163, 230, 53),  // Lime
    Color32::from_rgb(129, 140, 248), // Indigo
];

/// Returns a stable dark-studio accent color for a genre name.
pub fn genre_color(genre: &str) -> Color32 {
    let lower = genre.trim().to_ascii_lowercase();
    if lower == "unknown" {
        return Color32::from_rgb(251, 191, 36);
    }
    if lower == "dupes" {
        return Color32::from_rgb(167, 139, 250);
    }
    if lower == "ai_generated" {
        return Color32::from_rgb(248, 113, 113);
    }
    let mut hash: u32 = 2166136261;
    for b in lower.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    GENRE_PALETTE[(hash as usize) % GENRE_PALETTE.len()]
}

/// Maps a flat disk genre folder name into a virtual UI Genre Family (without altering disk paths).
pub fn genre_family(genre: &str) -> &'static str {
    let g = genre.trim().to_ascii_lowercase();
    if g.is_empty() || g == "unknown" || g == "dupes" || g == "ai_generated" || g == "loops" {
        return "Special / Holding";
    }
    if g.contains("drum & bass") || g.contains("dnb") || g.contains("jungle") || g.contains("neurofunk") {
        return "Drum & Bass";
    }
    if g.contains("techno") || g == "minimal" || g.contains("minimal deep tech") || g.contains("hardcore") || g.contains("acid") {
        return "Techno";
    }
    if g.contains("house") || g.contains("garage") || g.contains("ukg") || g.contains("amapiano") || g.contains("disco") || g.contains("nu-disco") {
        return "House";
    }
    if g.contains("trance") || g.contains("psy") || g.contains("progressive") || g.contains("uplifting") {
        return "Trance & Psy";
    }
    if g.contains("dubstep") || g.contains("bass") || g.contains("break") || g.contains("electro") && !g.contains("electronica") || g.contains("grime") || g.contains("trap") || g.contains("halftime") {
        return "Bass & Breaks";
    }
    if g.contains("hip-hop") || g.contains("hip hop") || g.contains("rap") || g.contains("r&b") || g.contains("rnb") || g.contains("afrobeats") || g.contains("dancehall") || g.contains("reggaeton") {
        return "Hip-Hop & Urban";
    }
    if g.contains("pop") || g.contains("synth") || g.contains("electronica") || g.contains("ambient") || g.contains("downtempo") || g.contains("idm") || g.contains("edm") || g.contains("indie") {
        return "Pop & Electronic";
    }
    "Other"
}

/// Groups flat genre counts into virtual UI families sorted by total tracks descending.
pub fn group_genres_by_family(genres: &[GenreCount]) -> Vec<(&'static str, usize, Vec<GenreCount>)> {
    let mut map: BTreeMap<&'static str, Vec<GenreCount>> = BTreeMap::new();
    for gc in genres {
        let fam = genre_family(&gc.genre);
        map.entry(fam).or_default().push(gc.clone());
    }

    let mut out: Vec<(&'static str, usize, Vec<GenreCount>)> = map
        .into_iter()
        .map(|(fam, mut items)| {
            items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.genre.cmp(&b.genre)));
            let total: usize = items.iter().map(|i| i.count).sum();
            (fam, total, items)
        })
        .collect();

    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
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
        assert!(GENRE_PALETTE.contains(&c1));
    }

    #[test]
    fn group_genres_by_family_groups_virtual_families_without_changing_names() {
        let counts = vec![
            GenreCount {
                genre: "Tech House".into(),
                count: 50,
            },
            GenreCount {
                genre: "Deep House".into(),
                count: 20,
            },
            GenreCount {
                genre: "Hard Techno".into(),
                count: 40,
            },
            GenreCount {
                genre: "Minimal".into(),
                count: 15,
            },
            GenreCount {
                genre: "Drum & Bass".into(),
                count: 30,
            },
        ];

        let grouped = group_genres_by_family(&counts);
        assert_eq!(grouped[0].0, "House");
        assert_eq!(grouped[0].1, 70);
        assert_eq!(grouped[0].2.len(), 2);

        assert_eq!(grouped[1].0, "Techno");
        assert_eq!(grouped[1].1, 55);

        assert_eq!(grouped[2].0, "Drum & Bass");
        assert_eq!(grouped[2].1, 30);
    }
}
