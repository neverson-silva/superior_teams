//! Pure visual notification badge component for navigation rail icons.
//!
//! Responsibilities are strictly visual:
//! - Content-driven geometry (circular for 1 digit, horizontal capsule for 2+ digits).
//! - Scoped theme token application (`railNotificationBadgeBackground` / `Foreground`).
//! - Absolute overlay anchored to the icon's own bounding box (`20 × 20` logical px)
//!   so the icon never shifts and approximately half of a 1-digit badge overlaps the
//!   icon's upper-right quadrant, matching Microsoft Teams.

use gpui::{AnyElement, Div, div, prelude::*, px, rgb};

use crate::ui::theme::Theme;

/// Logical bounding box matching the visible glyph area of a 24 px Fluent icon (`[2..22]`).
pub(crate) const RAIL_ICON_BOX_SIZE: f32 = 20.0;

/// Logical height (and minimum width for circular single-digit badges).
pub(crate) const NOTIFICATION_BADGE_HEIGHT: f32 = 16.0;
pub(crate) const NOTIFICATION_BADGE_MIN_WIDTH: f32 = 16.0;
pub(crate) const NOTIFICATION_BADGE_RADIUS: f32 = 8.0;
pub(crate) const NOTIFICATION_BADGE_HORIZONTAL_PADDING: f32 = 4.0;
pub(crate) const NOTIFICATION_BADGE_FONT_SIZE: f32 = 10.0;

/// Anchor offsets relative to the `20 × 20` logical icon bounding box.
///
/// With a `16 × 16` circular badge at `(top = -6, right = -8)` on a `20 × 20` icon:
/// - Badge horizontal span: `[12 .. 28]` -> `8 px` (50% of badge width) overlaps the icon.
/// - Badge vertical span: `[-6 .. 10]` -> upper-right quadrant overlap without clipping.
pub(crate) const NOTIFICATION_BADGE_TOP_OFFSET: f32 = -6.0;
pub(crate) const NOTIFICATION_BADGE_RIGHT_OFFSET: f32 = -8.0;

/// Pure visual specification for a notification badge, exposed for geometry tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NotificationBadgeMetrics {
    pub height: f32,
    pub min_width: f32,
    pub radius: f32,
    pub horizontal_padding: f32,
    pub font_size: f32,
    pub top_offset: f32,
    pub right_offset: f32,
    pub is_capsule: bool,
}

/// Computes deterministic badge metrics from the rendered text label.
///
/// - 1 character (e.g. `"6"`): exact circle (`16 × 16`, horizontal padding `0` so the
///   circle never stretches beyond `16 px`).
/// - 2+ characters (e.g. `"10"`): horizontal capsule (`h = 16`, `min_w = 16`, `px = 4`,
///   border-radius `8`) that expands horizontally with content while keeping height fixed.
pub(crate) fn badge_metrics(label: &str) -> NotificationBadgeMetrics {
    let char_count = label.chars().count();
    let is_capsule = char_count > 1;
    NotificationBadgeMetrics {
        height: NOTIFICATION_BADGE_HEIGHT,
        min_width: NOTIFICATION_BADGE_MIN_WIDTH,
        radius: NOTIFICATION_BADGE_RADIUS,
        horizontal_padding: if is_capsule {
            NOTIFICATION_BADGE_HORIZONTAL_PADDING
        } else {
            0.0
        },
        font_size: NOTIFICATION_BADGE_FONT_SIZE,
        top_offset: NOTIFICATION_BADGE_TOP_OFFSET,
        right_offset: NOTIFICATION_BADGE_RIGHT_OFFSET,
        is_capsule,
    }
}

/// Renders a standalone notification badge overlay positioned relative to its
/// parent `relative` icon container.
pub(crate) fn render_notification_badge(theme: Theme, label: &str) -> Div {
    let metrics = badge_metrics(label);
    let background = rgb(theme.color_rgb("railNotificationBadgeBackground"));
    let foreground = rgb(theme.color_rgb("railNotificationBadgeForeground"));

    let mut badge = div()
        .absolute()
        .top(px(metrics.top_offset))
        .right(px(metrics.right_offset))
        .h(px(metrics.height))
        .min_w(px(metrics.min_width))
        .rounded(px(metrics.radius))
        .bg(background)
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(metrics.font_size))
        .line_height(px(metrics.height))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(foreground);

    if metrics.horizontal_padding > 0.0 {
        badge = badge.px(px(metrics.horizontal_padding));
    } else {
        // Exact 16×16 circle for single-digit labels.
        badge = badge.w(px(metrics.min_width));
    }

    badge.child(label.to_owned())
}

/// Anchors `icon` inside a fixed `20 × 20` logical bounding box (`IconContainer`)
/// and overlays `badge_label` above it without participating in flex layout flow.
///
/// The icon's center position is invariant whether `badge_label` is `Some` or `None`.
pub(crate) fn render_icon_with_badge(
    theme: Theme,
    icon: AnyElement,
    badge_label: Option<&str>,
) -> Div {
    let mut container = div()
        .relative()
        .flex_none()
        .size(px(RAIL_ICON_BOX_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .child(icon);

    if let Some(label) = badge_label.map(str::trim).filter(|text| !text.is_empty()) {
        container = container.child(render_notification_badge(theme, label));
    }

    container
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_digit_badge_is_exact_circle_with_half_width_overlap() {
        let m = badge_metrics("6");
        assert!(!m.is_capsule);
        assert_eq!(m.height, 16.0);
        assert_eq!(m.min_width, 16.0);
        assert_eq!(m.radius, 8.0);
        assert_eq!(m.horizontal_padding, 0.0);
        assert_eq!(m.top_offset, -6.0);
        assert_eq!(m.right_offset, -8.0);

        // Badge horizontal span relative to 20px icon box: [20 - (-8) - 16 .. 20 - (-8)] = [12 .. 28].
        let badge_right = RAIL_ICON_BOX_SIZE - m.right_offset;
        let badge_left = badge_right - m.min_width;
        let overlap = RAIL_ICON_BOX_SIZE - badge_left;
        assert_eq!(overlap, 8.0);
        assert_eq!(overlap / m.min_width, 0.5);
    }

    #[test]
    fn multi_digit_badge_expands_horizontally_as_capsule_preserving_height() {
        let two = badge_metrics("10");
        assert!(two.is_capsule);
        assert_eq!(two.height, 16.0);
        assert_eq!(two.min_width, 16.0);
        assert_eq!(two.radius, 8.0);
        assert_eq!(two.horizontal_padding, 4.0);

        let capped = badge_metrics("99+");
        assert!(capped.is_capsule);
        assert_eq!(capped.height, two.height);
        assert_eq!(capped.radius, two.radius);
    }

    #[test]
    fn dark_theme_tokens_match_microsoft_teams_reference() {
        let dark = Theme::dark();
        assert_eq!(dark.color_rgb("railNotificationBadgeBackground"), 0xC94821);
        assert_eq!(dark.color_rgb("railNotificationBadgeForeground"), 0xFFFFFF);
        assert_eq!(dark.color_rgb("railActiveIcon"), 0x8085EE);
        assert_eq!(dark.color_rgb("railInactiveIcon"), 0xADADAD);
    }
}
