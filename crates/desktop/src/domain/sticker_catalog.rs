//! Teams sticker catalog entries from the MIT-licensed Rusty Teams project.
//! Sticker image bytes remain hosted by Microsoft's Teams CDN.

use std::sync::OnceLock;

const CATALOG: &str = include_str!("../../assets/teams_stickers.tsv");
const STICKER_CDN: &str = "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets";
const STICKER_ASSET_VERSION: u32 = 5;
const POPULAR_IDS: [&str; 6] = [
    "Clippy_HelloThere",
    "OfficeDrama_HighFive",
    "WordArt_Awesome",
    "Octocorn_Coffee",
    "Teamsquatch_Yes",
    "Bee_Angry",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickerCatalogEntry {
    pub id: &'static str,
    pub category: &'static str,
    pub file: &'static str,
    pub name: &'static str,
}

impl StickerCatalogEntry {
    pub fn url(self) -> String {
        format!(
            "{STICKER_CDN}/{category}-250x250/{file}?v={STICKER_ASSET_VERSION}",
            category = self.category.to_ascii_lowercase(),
            file = self.file,
        )
    }
}

fn catalog() -> &'static [StickerCatalogEntry] {
    static CATALOG_ENTRIES: OnceLock<Vec<StickerCatalogEntry>> = OnceLock::new();
    CATALOG_ENTRIES.get_or_init(|| {
        CATALOG
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                Some(StickerCatalogEntry {
                    id: fields.next()?,
                    category: fields.next()?,
                    file: fields.next()?,
                    name: fields.next()?,
                })
            })
            .collect()
    })
}

pub fn all() -> &'static [StickerCatalogEntry] {
    catalog()
}

pub fn find(id: &str) -> Option<&'static StickerCatalogEntry> {
    catalog().iter().find(|sticker| sticker.id == id)
}

pub fn popular() -> Vec<&'static StickerCatalogEntry> {
    POPULAR_IDS.iter().filter_map(|id| find(id)).collect()
}

pub fn categories() -> Vec<&'static str> {
    let mut found = Vec::new();
    for sticker in catalog() {
        if !found.contains(&sticker.category) {
            found.push(sticker.category);
        }
    }
    found
}

pub fn in_category(category: &str) -> Vec<&'static StickerCatalogEntry> {
    catalog()
        .iter()
        .filter(|sticker| sticker.category.eq_ignore_ascii_case(category))
        .collect()
}

pub fn search(query: &str) -> Vec<&'static StickerCatalogEntry> {
    let query = query.trim().to_lowercase();
    catalog()
        .iter()
        .filter(|sticker| {
            query.is_empty()
                || [sticker.name, sticker.id, sticker.category]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&query))
        })
        .collect()
}

pub fn category_label(category: &str) -> String {
    let mut label = String::new();
    let mut previous: Option<char> = None;
    for character in category.chars() {
        if character.is_uppercase() && previous.is_some_and(char::is_lowercase) {
            label.push(' ');
        }
        label.push(character);
        previous = Some(character);
    }
    label
        .split(' ')
        .enumerate()
        .map(|(index, word)| match word {
            "In" | "Of" | "And" if index > 0 => word.to_lowercase(),
            other => other.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_entries_resolve_to_the_teams_cdn() {
        assert_eq!(catalog().len(), CATALOG.lines().count());
        let clippy = find("Clippy_HelloThere").expect("popular catalog item");
        assert_eq!(
            clippy.url(),
            "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/clippy-250x250/Clippy_HelloThere.gif?v=5"
        );
    }

    #[test]
    fn catalog_search_and_categories_use_catalog_values() {
        assert!(
            search("hello there")
                .iter()
                .any(|sticker| sticker.id == "Clippy_HelloThere")
        );
        assert!(categories().contains(&"Clippy"));
        assert_eq!(category_label("OfficeDrama"), "Office Drama");
    }
}
