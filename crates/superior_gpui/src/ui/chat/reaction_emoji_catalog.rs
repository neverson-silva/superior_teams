use serde::Deserialize;
use std::{collections::HashMap, sync::OnceLock};

#[derive(Clone, Debug, Deserialize)]
pub(super) struct EmojiEntry {
    pub glyph: String,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct EmojiCategory {
    pub id: String,
    pub items: Vec<EmojiEntry>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct EmojiAsset {
    pub id: String,
}

static CATEGORIES: OnceLock<Vec<EmojiCategory>> = OnceLock::new();
static EMOJI_ASSETS: OnceLock<HashMap<String, EmojiAsset>> = OnceLock::new();

pub(super) fn categories() -> &'static [EmojiCategory] {
    CATEGORIES.get_or_init(|| {
        serde_json::from_str(include_str!("../../../assets/reaction-emoji-catalog.json"))
            .expect("bundled reaction emoji catalog is valid JSON")
    })
}

pub(super) fn asset(glyph: &str) -> Option<&'static EmojiAsset> {
    EMOJI_ASSETS
        .get_or_init(|| {
            let assets = serde_json::from_str::<HashMap<String, EmojiAsset>>(include_str!(
                "../../../assets/reaction-emoji-assets.json"
            ))
            .expect("bundled reaction emoji asset manifest is valid JSON");
            assets
                .into_iter()
                .map(|(glyph, asset)| (glyph.replace('\u{fe0f}', ""), asset))
                .collect()
        })
        .get(&glyph.replace('\u{fe0f}', ""))
}

pub(super) const DEFAULT_RECENTS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "😠"];

pub(super) const CATEGORY_ICONS: [(&str, &str); 11] = [
    ("recent", "ClockRegular"),
    ("smileys", "EmojiRegular"),
    ("gestures", "HandRightRegular"),
    ("people", "PeopleRegular"),
    ("animals", "AnimalPawPrintRegular"),
    ("food", "FoodRegular"),
    ("travel", "SparkleRegular"),
    ("activities", "SportRegular"),
    ("objects", "LightbulbRegular"),
    ("symbols", "SparkleRegular"),
    ("organization", "BuildingRegular"),
];
