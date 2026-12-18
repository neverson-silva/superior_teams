use crate::ui::theme::Theme;
use gpui::{Div, div, prelude::*, px, rgb, svg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenceBadgeVariant {
    ChatMessage,
    ChatList,
    ChatHeader,
    ChatProfileAvatar,
    ChatProfileStatus,
    UserProfile,
    TopBar,
    AccountMenuAvatar,
    AccountMenuStatus,
    AppRail,
    MeetingParticipant { compact: bool },
    ProfileStatusIcon,
}

impl PresenceBadgeVariant {
    fn geometry(self) -> BadgeGeometry {
        match self {
            Self::ChatMessage => BadgeGeometry {
                diameter: 12.,
                glyph_size: 10.,
                icon_set: PresenceIconSet::TenPixel,
            },
            Self::ChatList | Self::TopBar | Self::AccountMenuAvatar => BadgeGeometry::standard(10.),
            Self::ChatHeader => BadgeGeometry::standard(12.),
            Self::ChatProfileAvatar => BadgeGeometry::standard(20.),
            Self::ChatProfileStatus => BadgeGeometry::standard(16.),
            Self::UserProfile => BadgeGeometry::standard(12.),
            Self::AccountMenuStatus => BadgeGeometry::standard(12.),
            Self::AppRail => BadgeGeometry::standard(8.),
            Self::MeetingParticipant { compact: true } => BadgeGeometry::standard(11.),
            Self::MeetingParticipant { compact: false } => BadgeGeometry::standard(13.),
            Self::ProfileStatusIcon => BadgeGeometry::standard(16.),
        }
    }
}

#[derive(Clone, Copy)]
struct BadgeGeometry {
    diameter: f32,
    glyph_size: f32,
    icon_set: PresenceIconSet,
}

impl BadgeGeometry {
    const fn standard(diameter: f32) -> Self {
        Self {
            diameter,
            glyph_size: diameter,
            icon_set: PresenceIconSet::SixteenPixel,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresenceIconSet {
    TenPixel,
    SixteenPixel,
}

pub struct PresenceBadge {
    pub presence: String,
}
impl PresenceBadge {
    pub fn render(&self, theme: Theme) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.presence_badge.render_fn_1");
        render_for_context(theme, &self.presence, PresenceBadgeVariant::UserProfile)
    }
}

/// Positioned variant for profile surfaces that overlay presence on an avatar.
pub(super) fn render_for_context(
    theme: Theme,
    presence: &str,
    variant: PresenceBadgeVariant,
) -> impl IntoElement {
    badge(theme, presence, variant, theme.surface)
        .absolute()
        .right(px(-1.))
        .bottom(px(-1.))
}

/// Qt `PresenceBadge.qml`: a filled Fluent presence glyph over a status
/// background, or a ringed custom badge for out-of-office and unknown states.
/// The caller positions it.
pub(in crate::ui) fn badge(
    theme: Theme,
    presence: &str,
    variant: PresenceBadgeVariant,
    ring_color: u32,
) -> Div {
    let state = normalized_state(presence);
    let geometry = variant.geometry();
    let small_icon_set = geometry.icon_set == PresenceIconSet::TenPixel;
    let glyph_name = match (state, small_icon_set) {
        ("online", true) | ("out-of-office-available", true) => "PresenceAvailable10Filled",
        ("busy", true) => "PresenceBusy10Filled",
        ("away", true) => "PresenceAway10Filled",
        ("dnd", true) => "PresenceDnd10Filled",
        ("offline", true) => "PresenceOffline10Regular",
        ("unknown", true) => "PresenceUnknown10Regular",
        ("out-of-office" | "out-of-office-in-call", true) => "PresenceOof16Regular",
        ("online", false) => "PresenceAvailable16Filled",
        ("busy", false) => "PresenceBusy16Filled",
        ("away", false) => "PresenceAway16Filled",
        ("dnd", false) => "PresenceDnd16Filled",
        ("offline", false) => "PresenceOffline16Regular",
        ("out-of-office-available", false) => "PresenceAvailable16Regular",
        ("out-of-office" | "out-of-office-in-call", false) => "ArrowRightRegular",
        _ => "",
    };
    let glyph_color = match state {
        "online" | "out-of-office-available" => theme.color_rgb("chatPresenceAvailable"),
        "busy" => theme.color_rgb("chatPresenceBusy"),
        "away" => theme.color_rgb("chatPresenceAway"),
        "dnd" => theme.color_rgb("chatPresenceDnd"),
        "offline" => theme.muted,
        "unknown" if small_icon_set => theme.color_rgb("chatPresenceUnknown"),
        "out-of-office" | "out-of-office-in-call" if small_icon_set => {
            theme.color_rgb("chatPresenceOofBackground")
        }
        _ => theme.color_rgb("chatPresenceOnAccent"),
    };
    let badge_color = if small_icon_set {
        rgb(ring_color)
    } else {
        match state {
            "online" | "away" | "dnd" => theme.color("chatPresenceSymbolInk"),
            "offline" => theme.color("chatPresenceOfflineBadgeBackground"),
            "out-of-office" | "out-of-office-in-call" => theme.color("chatPresenceOofBackground"),
            _ => theme.color("transparent"),
        }
    };
    let custom_badge =
        !small_icon_set && matches!(state, "out-of-office" | "out-of-office-in-call" | "unknown");
    let glyph_size = if small_icon_set {
        geometry.glyph_size
    } else if glyph_name == "ArrowRightRegular" {
        geometry.diameter * if geometry.diameter == 16. { 0.875 } else { 0.8 }
    } else {
        geometry.diameter
    };
    let mut element = div()
        .relative()
        .flex_none()
        .size(px(geometry.diameter))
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
        let call_size = (geometry.diameter * 0.6).min(6.);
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
pub(crate) fn normalized_state(presence: &str) -> &'static str {
    let value = presence.trim().to_lowercase().replace('_', "-");
    match value.as_str() {
        "online" | "available" => "online",
        "busy" | "in-call" | "in-meeting" | "inacall" | "inconferencecall" | "inameeting" => "busy",
        "dnd" | "donotdisturb" | "urgentinterruptionsonly" | "presenting" | "focusing" => "dnd",
        "away" | "berightback" | "be-right-back" | "availableidle" | "available-idle"
        | "busyidle" | "busy-idle" | "inactive" => "away",
        "offline" | "offwork" | "appear-offline" => "offline",
        "out-of-office-available" => "out-of-office-available",
        "outofoffice" | "out-of-office" => "out-of-office",
        "out-of-office-in-call" | "outofoffice-in-call" => "out-of-office-in-call",
        _ => "unknown",
    }
}

/// Tint one of the white Fluent mask assets through GPUI's SVG alpha atlas.
/// The atlas rasterizes at the snapped physical bounds and invalidates its SVG
/// entries when a window changes display scale.
fn tinted_mask(name: &'static str, color: u32, size: f32) -> gpui::AnyElement {
    let path = crate::ui::assets::asset_path(&format!("fluent/{name}-mask.svg"));
    svg()
        .external_path(path.to_string_lossy().into_owned())
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{PresenceBadgeVariant, normalized_state};
    use crate::ui::theme::Theme;

    #[test]
    fn chat_message_presence_has_twelve_pixel_outer_badge_and_ten_pixel_symbol() {
        let geometry = PresenceBadgeVariant::ChatMessage.geometry();
        assert_eq!(geometry.diameter, 12.);
        assert_eq!(geometry.glyph_size, 10.);
    }

    #[test]
    fn semantic_variants_preserve_their_existing_context_sizes() {
        assert_eq!(PresenceBadgeVariant::ChatList.geometry().diameter, 10.);
        assert_eq!(PresenceBadgeVariant::TopBar.geometry().diameter, 10.);
        assert_eq!(PresenceBadgeVariant::UserProfile.geometry().diameter, 12.);
        assert_eq!(PresenceBadgeVariant::AppRail.geometry().diameter, 8.);
        assert_eq!(
            PresenceBadgeVariant::MeetingParticipant { compact: true }
                .geometry()
                .diameter,
            11.
        );
        assert_eq!(
            PresenceBadgeVariant::MeetingParticipant { compact: false }
                .geometry()
                .diameter,
            13.
        );
    }

    #[test]
    fn presence_names_keep_their_teams_visual_states() {
        for (input, expected) in [
            ("Available", "online"),
            ("Busy", "busy"),
            ("InACall", "busy"),
            ("DoNotDisturb", "dnd"),
            ("Away", "away"),
            ("BeRightBack", "away"),
            ("BusyIdle", "away"),
            ("Offline", "offline"),
            ("Unknown", "unknown"),
            ("OutOfOffice", "out-of-office"),
        ] {
            assert_eq!(normalized_state(input), expected, "{input}");
        }
    }

    #[test]
    fn dark_presence_palette_matches_the_live_teams_capture_and_reference() {
        let theme = Theme::dark();
        assert_eq!(theme.color_rgb("chatPresenceAvailable"), 0x3eb838);
        assert_eq!(theme.color_rgb("chatPresenceBusy"), 0xd13538);
        assert_eq!(theme.color_rgb("chatPresenceDnd"), 0xd13538);
        assert_eq!(theme.color_rgb("chatPresenceAway"), 0xdda72b);
        assert_eq!(theme.color_rgb("chatPresenceOffline"), 0x77777d);
        assert_eq!(theme.color_rgb("chatPresenceUnknown"), 0x77777d);
    }
}
