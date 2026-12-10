use std::{
    collections::HashMap,
    io::Cursor,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

use gpui::{AnyElement, IntoElement, img, prelude::*, px};

fn asset_path(relative: &str) -> PathBuf {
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
    img(asset_path(&format!("fluent/{file}")))
        .size(px(size))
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
    img(image).size(px(size)).into_any_element()
}

fn cached_rail_icon(
    name: &'static str,
    color: u32,
    image: impl FnOnce() -> gpui::Image,
) -> Arc<gpui::Image> {
    static TINTED_IMAGES: OnceLock<Mutex<HashMap<(&'static str, u32), Arc<gpui::Image>>>> =
        OnceLock::new();
    let key = (name, color & 0x00ff_ffff);
    TINTED_IMAGES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(key)
        .or_insert_with(|| Arc::new(image()))
        .clone()
}

pub fn image(relative: &str, size: f32) -> AnyElement {
    img(asset_path(relative)).size(px(size)).into_any_element()
}

/// These Qt Basic ToolButtons tint the Fluent shapes with palette.buttonText.
pub(super) fn rail_tool_icon(name: &'static str, color: u32) -> AnyElement {
    tinted_fluent_icon(name, color, 24.)
}

pub(super) fn tinted_fluent_icon(name: &'static str, color: u32, size: f32) -> AnyElement {
    let image = cached_rail_icon(name, color, || {
        let source = match name {
            "Apps24Regular" => include_str!("../../assets/fluent/Apps24Regular-muted.svg"),
            "Settings24Regular" => include_str!("../../assets/fluent/Settings24Regular-muted.svg"),
            "Settings24Filled" => include_str!("../../assets/fluent/Settings24Filled-muted.svg"),
            "AddRegular" => include_str!("../../assets/fluent/AddRegular-muted.svg"),
            "EditRegular" => include_str!("../../assets/fluent/EditRegular-muted.svg"),
            _ => unreachable!("tinted icon must have a bundled Fluent asset"),
        };
        let svg = source.replace("#bdbdbd", &format!("#{color:06x}"));
        gpui::Image::from_bytes(gpui::ImageFormat::Svg, svg.into_bytes())
    });
    img(image).size(px(size)).into_any_element()
}
