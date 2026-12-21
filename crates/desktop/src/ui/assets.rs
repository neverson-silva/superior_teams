use std::{
    collections::{HashMap, VecDeque},
    io::Cursor,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use crate::ui::theme::Theme;
use gpui::{AnyElement, IntoElement, img, prelude::*, px, rgb, svg};

pub(crate) fn asset_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join(relative)
}

fn fluent_asset_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/fluent-icons.json"))
            .expect("the Fluent icon index must be valid JSON")
    })
}

/// Load the licensed Fluent SVG variant that matches the requested theme tone.
pub fn fluent_icon(name: &str, tone: &str, size: f32) -> AnyElement {
    let candidates = [
        format!("{name}-{tone}.svg"),
        format!("{name}-brand.svg"),
        format!("{name}-dark.svg"),
        format!("{name}-light.svg"),
        format!("{name}-muted.svg"),
    ];
    let Some(file) = candidates
        .iter()
        .find(|candidate| fluent_asset_names().iter().any(|asset| asset == *candidate))
    else {
        return gpui::div()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child("•")
            .into_any_element();
    };
    let vector_file = canonical_fluent_file(file);
    let relative = format!("fluent/{vector_file}");
    match if tone == "white" {
        Some(0xFFFFFF)
    } else {
        fluent_asset_color(file)
    } {
        Some(color) => vector_icon(&relative, color, size, false),
        None => img(asset_path(&relative)).size(px(size)).into_any_element(),
    }
}

fn canonical_fluent_file(selected: &str) -> String {
    // The four normal theme tones share their SVG geometry; use one path so
    // GPUI's alpha atlas can reuse the same raster across light and dark UIs.
    // Accent-only variants can intentionally use different silhouettes.
    let Some(stem) = selected.strip_suffix(".svg") else {
        return selected.to_owned();
    };
    let Some((name, tone)) = stem.rsplit_once('-') else {
        return selected.to_owned();
    };
    if !matches!(tone, "brand" | "dark" | "light" | "muted") {
        return selected.to_owned();
    }
    let candidate = format!("{name}-brand.svg");
    if fluent_asset_names().iter().any(|asset| asset == &candidate) {
        candidate
    } else {
        selected.to_owned()
    }
}

fn fluent_asset_color(file: &str) -> Option<u32> {
    let stem = file.strip_suffix(".svg")?;
    let (name, tone) = stem.rsplit_once('-')?;
    let dark = Theme::dark();
    let light = Theme::from_variant(crate::ui::theme::ThemeVariant::Light);
    Some(match tone {
        "brand" => dark.color_rgb("brandBright"),
        "dark" => dark.color_rgb("appText"),
        "light" => light.color_rgb("muted"),
        "muted" => dark.color_rgb("muted"),
        "danger" if name == "DismissRegular" => dark.color_rgb("danger"),
        "danger" => dark.color_rgb("danger"),
        "good" => dark.color_rgb("good"),
        "black" => light.color_rgb("appText"),
        "white" | "mask" => dark.color_rgb("textOnAccent"),
        _ => return None,
    })
}

fn vector_icon(relative: &str, color: u32, size: f32, no_shrink: bool) -> AnyElement {
    let element = svg()
        .external_path(asset_path(relative).to_string_lossy().into_owned())
        .size(px(size))
        .text_color(rgb(color));
    if no_shrink {
        element.flex_none().into_any_element()
    } else {
        element.into_any_element()
    }
}

/// A crisp minimize glyph for compact window controls. The Fluent Subtract
/// outline is a hairline at titlebar sizes and can disappear after scaling.
pub fn minimize_window_glyph(color: u32, width: f32) -> AnyElement {
    gpui::div()
        .w(px(width))
        .h(px(2.))
        .flex_none()
        .rounded_full()
        .bg(rgb(color))
        .into_any_element()
}

/// Load and colorize one of the white alpha-mask images used by the original
/// app navigation rail, matching QML's `MultiEffect` colorization.
pub fn app_rail_image(name: &'static str, size: f32, color: u32) -> AnyElement {
    let image = cached_rail_icon(name, color, || {
        let source = match name {
            "Activity" => include_bytes!("../../assets/app-rail/Activity.png").as_slice(),
            "Calendar" => include_bytes!("../../assets/app-rail/Calendar.png").as_slice(),
            "Calls" => include_bytes!("../../assets/app-rail/Calls.png").as_slice(),
            "Chat" => include_bytes!("../../assets/app-rail/Chat.png").as_slice(),
            "OneDrive" => include_bytes!("../../assets/app-rail/OneDrive.png").as_slice(),
            "Teams" => include_bytes!("../../assets/app-rail/Teams.png").as_slice(),
            "VivaEngage" => include_bytes!("../../assets/app-rail/VivaEngage.png").as_slice(),
            _ => return gpui::Image::empty(),
        };
        let mut pixels = image::load_from_memory(source)
            .expect("bundled rail icon must be a valid PNG")
            .to_rgba8();
        let [_, r, g, b] = color.to_be_bytes();
        for pixel in pixels.pixels_mut() {
            pixel[0] = r;
            pixel[1] = g;
            pixel[2] = b;
        }
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(pixels)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .expect("bundled rail icon must be encodable as PNG");
        gpui::Image::from_bytes(gpui::ImageFormat::Png, encoded.into_inner())
    });
    img(image).flex_none().size(px(size)).into_any_element()
}

const MAX_TINTED_IMAGES: usize = 64;

#[derive(Default)]
struct TintedImageCache {
    entries: HashMap<(&'static str, u32), Arc<gpui::Image>>,
    order: VecDeque<(&'static str, u32)>,
}

static EVICTED_TINTED_IMAGES: OnceLock<Mutex<Vec<Arc<gpui::Image>>>> = OnceLock::new();

pub(in crate::ui) fn drain_evicted_tinted_images(cx: &mut gpui::App) {
    let Some(slot) = EVICTED_TINTED_IMAGES.get() else {
        return;
    };
    let evicted = {
        let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_empty() {
            return;
        }
        std::mem::take(&mut *guard)
    };
    for image in evicted {
        image.remove_asset(cx);
    }
}

fn cached_rail_icon(
    name: &'static str,
    color: u32,
    image: impl FnOnce() -> gpui::Image,
) -> Arc<gpui::Image> {
    static TINTED_IMAGES: OnceLock<Mutex<TintedImageCache>> = OnceLock::new();
    let key = (name, color & 0x00ff_ffff);
    let mut cache = TINTED_IMAGES
        .get_or_init(|| Mutex::new(TintedImageCache::default()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(existing) = cache.entries.get(&key) {
        return existing.clone();
    }
    let created = Arc::new(image());
    while cache.entries.len() >= MAX_TINTED_IMAGES {
        let Some(oldest) = cache.order.pop_front() else {
            break;
        };
        if let Some(evicted) = cache.entries.remove(&oldest) {
            let slot = EVICTED_TINTED_IMAGES.get_or_init(|| Mutex::new(Vec::new()));
            slot.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(evicted);
        }
    }
    cache.entries.insert(key, created.clone());
    cache.order.push_back(key);
    created
}

pub fn image(relative: &str, size: f32) -> AnyElement {
    img(asset_path(relative)).size(px(size)).into_any_element()
}

pub(super) fn tinted_fluent_icon(name: &'static str, color: u32, size: f32) -> AnyElement {
    let file = match name {
        "Alert24Regular" => "Alert24Regular-muted.svg",
        "Alert24Filled" => "Alert24Filled-muted.svg",
        "Chat24Regular" => "Chat24Regular-muted.svg",
        "Chat24Filled" => "Chat24Filled-muted.svg",
        "ChatRegular" => "ChatRegular-muted.svg",
        "ChatAddRegular" => "ChatAddRegular-muted.svg",
        "PeopleTeam24Regular" => "PeopleTeam24Regular-muted.svg",
        "PeopleTeam24Filled" => "PeopleTeam24Filled-muted.svg",
        "CalendarMonth24Regular" => "CalendarMonth24Regular-muted.svg",
        "CalendarMonth24Filled" => "CalendarMonth24Filled-muted.svg",
        "CalendarClockRegular" => "CalendarClockRegular-muted.svg",
        "Call24Regular" => "Call24Regular-muted.svg",
        "Apps24Regular" => "Apps24Regular-muted.svg",
        "Apps16Regular" => "Apps16Regular-muted.svg",
        "Settings24Regular" => "Settings24Regular-muted.svg",
        "Settings24Filled" => "Settings24Filled-muted.svg",
        "ChevronDownRegular" => "ChevronDownRegular-muted.svg",
        "CheckmarkRegular" => "CheckmarkRegular-muted.svg",
        "AddRegular" => "AddRegular-muted.svg",
        "EditRegular" => "EditRegular-muted.svg",
        "TranslateRegular" => "TranslateRegular-muted.svg",
        "TextEditStyleRegular" => "TextEditStyleRegular-muted.svg",
        "ClockRegular" => "ClockRegular-muted.svg",
        "WindowHeaderHorizontalRegular" => "WindowHeaderHorizontalRegular-muted.svg",
        "DesktopToolboxRegular" => "DesktopToolboxRegular-muted.svg",
        "ShareScreenStartRegular" => "ShareScreenStartRegular-muted.svg",
        "OptionsRegular" => "OptionsRegular-muted.svg",
        "WeatherMoonRegular" => "WeatherMoonRegular-muted.svg",
        "EmojiRegular" => "EmojiRegular-muted.svg",
        "CalendarMonthRegular" => "CalendarMonthRegular-muted.svg",
        "PeopleRegular" => "PeopleRegular-muted.svg",
        "Important16Filled" => "Important16Filled-muted.svg",
        other => {
            let candidate = format!("{other}-muted.svg");
            fluent_asset_names()
                .iter()
                .find(|asset| asset.as_str() == candidate.as_str())
                .map(String::as_str)
                .unwrap_or("InfoRegular-muted.svg")
        }
    };
    vector_icon(
        &format!("fluent/{}", canonical_fluent_file(file)),
        color,
        size,
        true,
    )
}

/// Fluent `DiamondDismissFilled` glyph used by `MostSevere` shell banners.
pub(super) fn diamond_dismiss_filled_icon(color: u32, size: f32) -> AnyElement {
    inline_fluent_svg_icon(
        "DiamondDismissFilled",
        "M7.88 2.88a3 3 0 0 1 4.24 0l5 5a3 3 0 0 1 0 4.24l-5 5a3 3 0 0 1-4.24 0l-5-5a3 3 0 0 1 0-4.24l5-5Zm-.03 4.27a.5.5 0 1 0-.7.7L9.29 10l-2.14 2.15a.5.5 0 0 0 .7.7L10 10.71l2.15 2.14a.5.5 0 0 0 .7-.7L10.71 10l2.14-2.15a.5.5 0 0 0-.7-.7L10 9.29 7.85 7.15Z",
        color,
        size,
    )
}

fn inline_fluent_svg_icon(
    _cache_name: &'static str,
    path_data: &'static str,
    color: u32,
    size: f32,
) -> AnyElement {
    let source = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\" viewBox=\"0 0 20 20\" fill=\"#{color:06x}\"><path d=\"{path_data}\"/></svg>"
    );
    svg()
        .data(source.as_bytes())
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
        .into_any_element()
}

/// Fluent `PhoneDesktopAddRegular` glyph used by the active call on another device banner.
pub(super) fn phone_desktop_add_icon(color: u32, size: f32) -> AnyElement {
    inline_fluent_svg_icon(
        "PhoneDesktopAddRegular",
        "M19 5.5a4.5 4.5 0 1 1-9 0 4.5 4.5 0 0 1 9 0Zm-4-2a.5.5 0 0 0-1 0V5h-1.5a.5.5 0 0 0 0 1H14v1.5a.5.5 0 0 0 1 0V6h1.5a.5.5 0 0 0 0-1H15V3.5Zm2 7.5v-.6c.36-.18.7-.4 1-.66V11a2 2 0 0 1-2 2h-3v2h1.5a.5.5 0 0 1 0 1H9v-1h3v-2H9v-1h7a1 1 0 0 0 1-1Zm-6.74-9c-.26.3-.48.64-.66 1H6a1 1 0 0 0-1 1v3H4V4c0-1.1.9-2 2-2h4.26ZM4 15.5c0-.28.22-.5.5-.5h1a.5.5 0 0 1 0 1h-1a.5.5 0 0 1-.5-.5Zm-2-6C2 8.67 2.67 8 3.5 8h3C7.33 8 8 8.67 8 9.5v7c0 .83-.67 1.5-1.5 1.5h-3A1.5 1.5 0 0 1 2 16.5v-7ZM3.5 9a.5.5 0 0 0-.5.5v7c0 .28.22.5.5.5h3a.5.5 0 0 0 .5-.5v-7a.5.5 0 0 0-.5-.5h-3Z",
        color,
        size,
    )
}

/// Fluent `PhoneDesktopRegular` glyph for "Adicionar este dispositivo".
pub(super) fn phone_desktop_icon(color: u32, size: f32) -> AnyElement {
    inline_fluent_svg_icon(
        "PhoneDesktopRegular",
        "M6 3h10a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H9v1h3v2H9v1h5.5a.5.5 0 0 0 0-1H13v-2h3a2 2 0 0 0 2-2V4a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v3h1V4a1 1 0 0 1 1-1ZM4.5 15a.5.5 0 0 0 0 1h1a.5.5 0 0 0 0-1h-1ZM2 9.5C2 8.67 2.67 8 3.5 8h3C7.33 8 8 8.67 8 9.5v7c0 .83-.67 1.5-1.5 1.5h-3A1.5 1.5 0 0 1 2 16.5v-7ZM3.5 9a.5.5 0 0 0-.5.5v7c0 .28.22.5.5.5h3a.5.5 0 0 0 .5-.5v-7a.5.5 0 0 0-.5-.5h-3Z",
        color,
        size,
    )
}

/// Fluent `TvArrowRightRegular` glyph for "Transferir para este dispositivo".
pub(super) fn tv_arrow_right_icon(color: u32, size: f32) -> AnyElement {
    inline_fluent_svg_icon(
        "TvArrowRightRegular",
        "M19 5.5a4.5 4.5 0 1 1-9 0 4.5 4.5 0 0 1 9 0Zm-2.15.35A.5.5 0 0 0 17 5.5a.5.5 0 0 0-.15-.35l-2-2a.5.5 0 0 0-.7.7L15.29 5H12.5a.5.5 0 0 0 0 1h2.8l-1.15 1.15a.5.5 0 0 0 .7.7l2-2ZM17 13v-2.6c.36-.18.7-.4 1-.66V13a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6c0-1.1.9-2 2-2h5.2c-.08.32-.15.66-.18 1H4a1 1 0 0 0-1 1v7a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1ZM5 16.5c0-.28.22-.5.5-.5h9a.5.5 0 0 1 0 1h-9a.5.5 0 0 1-.5-.5Z",
        color,
        size,
    )
}

/// Fluent `DismissRegular` 20px glyph for banner dismiss button.
pub(super) fn dismiss_regular_icon(color: u32, size: f32) -> AnyElement {
    inline_fluent_svg_icon(
        "DismissRegular20",
        "m4.09 4.22.06-.07a.5.5 0 0 1 .63-.06l.07.06L10 9.29l5.15-5.14a.5.5 0 0 1 .63-.06l.07.06c.18.17.2.44.06.63l-.06.07L10.71 10l5.14 5.15c.18.17.2.44.06.63l-.06.07a.5.5 0 0 1-.63.06l-.07-.06L10 10.71l-5.15 5.14a.5.5 0 0 1-.63.06l-.07-.06a.5.5 0 0 1-.06-.63l.06-.07L9.29 10 4.15 4.85a.5.5 0 0 1-.06-.63l.06-.07-.06.07Z",
        color,
        size,
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{asset_path, canonical_fluent_file, fluent_asset_color};

    #[test]
    fn bundled_fluent_svg_assets_are_monochrome_with_known_tint_colors() {
        let directory = asset_path("fluent");
        for entry in std::fs::read_dir(&directory).expect("Fluent assets directory exists") {
            let entry = entry.expect("Fluent asset entry is readable");
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("svg") {
                continue;
            }

            let filename = path.file_name().unwrap().to_string_lossy();
            let expected = fluent_asset_color(&filename)
                .unwrap_or_else(|| panic!("unmapped Fluent SVG tint: {filename}"));
            let source = std::fs::read_to_string(&path).expect("Fluent SVG is readable");
            let colors = source
                .match_indices('#')
                .filter_map(|(index, _)| {
                    let hex = source.get(index + 1..index + 7)?;
                    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return None;
                    }
                    u32::from_str_radix(hex, 16).ok()
                })
                .collect::<HashSet<_>>();

            assert_eq!(
                colors,
                HashSet::from([expected]),
                "{filename} must use the exact single color supplied to GPUI's vector mask"
            );

            let canonical_path = directory.join(canonical_fluent_file(&filename));
            let canonical_source = std::fs::read_to_string(canonical_path)
                .expect("canonical Fluent SVG variant is readable");
            assert_eq!(
                normalize_palette(&source),
                normalize_palette(&canonical_source),
                "{filename} must share geometry with the canonical atlas source"
            );
        }
    }

    fn normalize_palette(source: &str) -> String {
        let mut normalized = source.to_ascii_lowercase();
        for color in [
            "#8b8cc7", "#f1f1f1", "#616161", "#bdbdbd", "#d13438", "#f26b78", "#35d07f", "#000000",
            "#ffffff",
        ] {
            normalized = normalized.replace(color, "#palette");
        }
        normalized
    }
}
