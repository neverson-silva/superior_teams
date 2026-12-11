use crate::ui::theme::Theme;
use gpui::{Div, Rgba, div, img, prelude::*, px, rgb};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

pub struct PresenceBadge {
    pub presence: String,
}
impl PresenceBadge {
    pub fn render(&self, theme: Theme) -> impl IntoElement {
        render(theme, &self.presence)
    }
}

pub(super) fn render(theme: Theme, presence: &str) -> impl IntoElement {
    render_sized(theme, presence, 12.)
}

/// Positioned variant kept for the profile surfaces that already overlay the
/// badge on an avatar corner.
pub(super) fn render_sized(theme: Theme, presence: &str, diameter: f32) -> impl IntoElement {
    badge(theme, presence, diameter, theme.surface)
        .absolute()
        .right(px(-1.))
        .bottom(px(-1.))
}

/// Qt `PresenceBadge.qml`: a filled Fluent presence glyph over a status
/// background, or a ringed custom badge for out-of-office and unknown states.
/// The caller positions it.
pub(in crate::ui) fn badge(theme: Theme, presence: &str, diameter: f32, ring_color: u32) -> Div {
    let state = normalized_state(presence);
    let glyph_name = match state {
        "online" => "PresenceAvailable16Filled",
        "busy" => "PresenceBusy16Filled",
        "away" => "PresenceAway16Filled",
        "dnd" => "PresenceDnd16Filled",
        "offline" => "PresenceOffline16Regular",
        "out-of-office-available" => "PresenceAvailable16Regular",
        "out-of-office" | "out-of-office-in-call" => "ArrowRightRegular",
        _ => "",
    };
    let glyph_color = match state {
        "online" | "out-of-office-available" => theme.color_rgb("chatPresenceAvailable"),
        "busy" => theme.color_rgb("chatPresenceBusy"),
        "away" => theme.color_rgb("chatPresenceAway"),
        "dnd" => theme.color_rgb("chatPresenceDnd"),
        "offline" => theme.muted,
        _ => theme.color_rgb("chatPresenceOnAccent"),
    };
    let badge_color = match state {
        "online" | "away" | "dnd" => theme.color("chatPresenceSymbolInk"),
        "offline" => theme.color("chatPresenceOfflineBadgeBackground"),
        "out-of-office" | "out-of-office-in-call" => theme.color("chatPresenceOofBackground"),
        _ => transparent(),
    };
    let custom_badge = matches!(state, "out-of-office" | "out-of-office-in-call" | "unknown");
    let glyph_size = if glyph_name == "ArrowRightRegular" {
        diameter * if diameter == 16. { 0.875 } else { 0.8 }
    } else {
        diameter
    };
    let mut element = div()
        .relative()
        .flex_none()
        .size(px(diameter))
        .rounded_full()
        .bg(badge_color);
    if custom_badge {
        // Theme.qml `chatPresenceBadgeBorderWidth`.
        element = element.border_2().border_color(rgb(if state == "unknown" {
            theme.color_rgb("chatPresenceUnknown")
        } else {
            ring_color
        }));
    }
    if !glyph_name.is_empty() {
        element = element.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(tinted_mask(glyph_name, glyph_color, glyph_size)),
        );
    }
    if state == "out-of-office-in-call" {
        let call_size = (diameter * 0.6).min(6.);
        element = element.child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .size(px(call_size))
                .rounded_full()
                .bg(rgb(theme.color_rgb("chatPresenceOofBackground")))
                .child(tinted_mask(
                    "CallConnectingRegular",
                    theme.color_rgb("chatPresenceOnAccent"),
                    call_size,
                )),
        );
    }
    element
}

/// Same state table as `PresenceBadge.qml::normalizedState`.
fn normalized_state(presence: &str) -> &'static str {
    let value = presence.trim().to_lowercase().replace('_', "-");
    match value.as_str() {
        "online" | "available" => "online",
        "busy" | "busyidle" | "in-call" | "in-meeting" | "inacall" | "inconferencecall"
        | "inameeting" => "busy",
        "dnd" | "donotdisturb" | "urgentinterruptionsonly" | "presenting" | "focusing" => "dnd",
        "away" | "berightback" | "be-right-back" | "availableidle" | "available-idle"
        | "inactive" => "away",
        "offline" | "offwork" | "appear-offline" => "offline",
        "out-of-office-available" => "out-of-office-available",
        "outofoffice" | "out-of-office" => "out-of-office",
        "out-of-office-in-call" | "outofoffice-in-call" => "out-of-office-in-call",
        _ => "unknown",
    }
}

fn transparent() -> Rgba {
    Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    }
}

const MAX_PRESENCE_MASKS: usize = 32;

#[derive(Default)]
struct MaskCache {
    entries: HashMap<(&'static str, u32), Option<Arc<gpui::Image>>>,
    order: VecDeque<(&'static str, u32)>,
}

static EVICTED_PRESENCE_MASKS: OnceLock<Mutex<Vec<Arc<gpui::Image>>>> = OnceLock::new();

pub(in crate::ui) fn drain_evicted_presence_masks(cx: &mut gpui::App) {
    let Some(slot) = EVICTED_PRESENCE_MASKS.get() else {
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

/// Recolor one of the white Fluent `-mask.svg` assets, the GPUI equivalent of
/// the QML `MultiEffect` colorization. Images are cached per glyph and color
/// so rendering only clones an `Arc`.
fn tinted_mask(name: &'static str, color: u32, size: f32) -> gpui::AnyElement {
    static MASKS: OnceLock<Mutex<MaskCache>> = OnceLock::new();
    let key = (name, color & 0x00ff_ffff);
    let image = {
        let mut cache = MASKS
            .get_or_init(|| Mutex::new(MaskCache::default()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = cache.entries.get(&key) {
            existing.clone()
        } else {
            let color = key.1;
            let loaded = (|| {
                let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("assets/fluent")
                    .join(format!("{name}-mask.svg"));
                let source = std::fs::read_to_string(path).ok()?;
                // Rasterize above the badge size so Retina displays stay crisp;
                // the viewBox keeps the original Fluent geometry.
                let source = with_raster_size(&source, 64)
                    .replace("#ffffff", &format!("#{color:06x}"))
                    .replace("#FFFFFF", &format!("#{color:06x}"));
                Some(Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Svg,
                    source.into_bytes(),
                )))
            })();
            while cache.entries.len() >= MAX_PRESENCE_MASKS {
                let Some(oldest) = cache.order.pop_front() else {
                    break;
                };
                if let Some(Some(evicted)) = cache.entries.remove(&oldest) {
                    let slot = EVICTED_PRESENCE_MASKS.get_or_init(|| Mutex::new(Vec::new()));
                    slot.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(evicted);
                }
            }
            cache.entries.insert(key, loaded.clone());
            cache.order.push_back(key);
            loaded
        }
    };
    match image {
        Some(image) => img(image).size(px(size)).flex_none().into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

fn with_raster_size(svg: &str, size: u32) -> String {
    let Some(tag_end) = svg.find('>') else {
        return svg.to_owned();
    };
    let (tag, rest) = svg.split_at(tag_end);
    let mut tag = tag.to_owned();
    for attribute in ["width=\"", "height=\""] {
        if let Some(start) = tag.find(&format!(" {attribute}")) {
            let value_start = start + 1 + attribute.len();
            if let Some(value_len) = tag[value_start..].find('"') {
                tag.replace_range(value_start..value_start + value_len, &size.to_string());
            }
        }
    }
    format!("{tag}{rest}")
}
