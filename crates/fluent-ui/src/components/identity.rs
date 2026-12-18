//! Identity and content composition components ported from Fluent React.
//!
//! The builders preserve Fluent's public variant choices and semantics while
//! composing GPUI elements directly. They are independent of the host app.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, FocusHandle, KeyDownEvent, Render,
    SharedString, Subscription, Window, div, img, px,
};

use crate::{
    Color, ResolvedTheme, ThemeId,
    foundations::{Elevation, Radius, Spacing},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarShape {
    #[default]
    Circular,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarColor {
    #[default]
    Neutral,
    Brand,
    Colorful,
    Named(AvatarNamedColor),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarNamedColor {
    DarkRed,
    Cranberry,
    Red,
    Pumpkin,
    Peach,
    Marigold,
    Gold,
    Brass,
    Brown,
    Forest,
    Seafoam,
    DarkGreen,
    LightTeal,
    Teal,
    Steel,
    Blue,
    RoyalBlue,
    Cornflower,
    Navy,
    Lavender,
    Purple,
    Grape,
    Lilac,
    Pink,
    Magenta,
    Plum,
    Beige,
    Mink,
    Platinum,
    #[default]
    Anchor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarActive {
    #[default]
    Unset,
    Active,
    Inactive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarActiveAppearance {
    #[default]
    Ring,
    Shadow,
    RingShadow,
}

#[derive(Clone)]
pub struct Avatar {
    name: Option<SharedString>,
    initials: Option<SharedString>,
    icon: Option<Rc<dyn Fn() -> AnyElement>>,
    image: Option<SharedString>,
    size: f32,
    shape: AvatarShape,
    color: AvatarColor,
    color_key: Option<SharedString>,
    active: AvatarActive,
    active_appearance: AvatarActiveAppearance,
    presence: Option<(crate::components::PresenceStatus, bool)>,
    theme: ResolvedTheme,
    aria_label: Option<SharedString>,
}

impl Avatar {
    pub const KIND: super::ComponentKind = super::ComponentKind::Avatar;

    pub fn new(theme: ResolvedTheme) -> Self {
        Self {
            name: None,
            initials: None,
            icon: None,
            image: None,
            size: 32.0,
            shape: AvatarShape::Circular,
            color: AvatarColor::Neutral,
            color_key: None,
            active: AvatarActive::Unset,
            active_appearance: AvatarActiveAppearance::Ring,
            presence: None,
            theme,
            aria_label: None,
        }
    }

    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Override the accessible name that Fluent derives from the avatar's
    /// name/initials, presence badge and active state.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    /// Explicit initials override the generated initials, like Fluent's slot.
    pub fn initials(mut self, initials: impl Into<SharedString>) -> Self {
        self.initials = Some(initials.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        let icon = icon.into();
        self.icon = Some(Rc::new(move || {
            div().child(icon.clone()).into_any_element()
        }));
        self
    }

    pub fn icon_view(mut self, render: impl Fn() -> AnyElement + 'static) -> Self {
        self.icon = Some(Rc::new(render));
        self
    }

    pub fn image(mut self, source: impl Into<SharedString>) -> Self {
        self.image = Some(source.into());
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = supported_avatar_size(size);
        self
    }

    pub fn shape(mut self, shape: AvatarShape) -> Self {
        self.shape = shape;
        self
    }

    pub fn color(mut self, color: AvatarColor) -> Self {
        self.color = color;
        self
    }

    /// Stable key used by Fluent's colorful hash when no person name exists.
    pub fn color_key(mut self, key: impl Into<SharedString>) -> Self {
        self.color_key = Some(key.into());
        self
    }

    pub fn active(mut self, active: AvatarActive) -> Self {
        self.active = active;
        self
    }
    pub fn active_appearance(mut self, appearance: AvatarActiveAppearance) -> Self {
        self.active_appearance = appearance;
        self
    }

    pub fn active_shadow(mut self, enabled: bool) -> Self {
        self.active_appearance = if enabled {
            AvatarActiveAppearance::RingShadow
        } else {
            AvatarActiveAppearance::Ring
        };
        self
    }

    pub fn presence(mut self, status: crate::components::PresenceStatus) -> Self {
        self.presence = Some((status, false));
        self
    }

    pub fn out_of_office(mut self, status: crate::components::PresenceStatus) -> Self {
        self.presence = Some((status, true));
        self
    }

    pub fn render(self) -> AnyElement {
        self.into_element()
    }

    fn into_element(self) -> AnyElement {
        let size = self.size;
        let radius = match self.shape {
            AvatarShape::Circular => size,
            AvatarShape::Square => match size as u32 {
                16 | 20 | 24 | 28 | 32 => Radius::SMALL,
                36 | 40 | 48 => Radius::MEDIUM,
                _ => Radius::LARGE,
            },
        };
        let (background, foreground) = avatar_colors(
            self.color,
            self.color_key.as_deref().or(self.name.as_deref()),
            self.theme,
        );
        let initials = self
            .initials
            .as_ref()
            .map(|value| value.to_string())
            .unwrap_or_else(|| initials(self.name.as_deref(), size <= 16.0));
        let has_initials = !initials.is_empty();
        let name = self
            .name
            .clone()
            .unwrap_or_else(|| self.initials.clone().unwrap_or_else(|| "Person".into()));
        let accessible_name = self.aria_label.clone().unwrap_or_else(|| {
            let mut label = name.to_string();
            if let Some((status, out_of_office)) = self.presence {
                label.push_str(", ");
                label.push_str(presence_label(status));
                if out_of_office && status != crate::components::PresenceStatus::OutOfOffice {
                    label.push_str(" out of office");
                }
            }
            match self.active {
                AvatarActive::Unset => {}
                AvatarActive::Active => label.push_str(", active"),
                AvatarActive::Inactive => label.push_str(", inactive"),
            }
            label.into()
        });
        let mut root = div()
            .id("fluent-avatar")
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(px(radius))
            .overflow_hidden()
            .bg(background.to_gpui())
            .text_color(foreground.to_gpui())
            .text_size(px(avatar_font_size(size)))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .role(gpui::Role::Image)
            .aria_label(accessible_name);
        if has_initials {
            root = root.child(initials);
        } else {
            let icon_size = avatar_icon_size(size);
            let icon = self
                .icon
                .as_ref()
                .map(|render| render())
                .unwrap_or_else(|| default_person_icon(size, foreground));
            root = root.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(icon_size))
                    .child(icon),
            );
        }

        // Initials stay beneath the image so a failed image load naturally
        // reveals the same fallback Fluent renders after its onError handler.
        if let Some(source) = self.image {
            root = root.child(
                img(source)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover),
            );
        }

        if self.active != AvatarActive::Unset {
            let active = self.active;
            root = root
                .opacity(if active == AvatarActive::Inactive {
                    0.8
                } else {
                    1.0
                })
                .when(
                    active == AvatarActive::Active
                        && self.active_appearance != AvatarActiveAppearance::Shadow,
                    |root| {
                        root.border_2()
                            .border_color(self.theme.colors.focus_stroke.to_gpui())
                    },
                );
            if active == AvatarActive::Active
                && matches!(
                    self.active_appearance,
                    AvatarActiveAppearance::Shadow | AvatarActiveAppearance::RingShadow
                )
            {
                root = root.shadow(Elevation::Level4.gpui_shadows(&self.theme));
            }
        }

        if let Some((status, out_of_office)) = self.presence {
            let badge_size = avatar_presence_size(size);
            let badge_color = presence_color(status, self.theme);
            let mut badge = div()
                .id("fluent-avatar-presence")
                .absolute()
                .right_0()
                .bottom_0()
                .size(px(badge_size))
                .rounded_full()
                .border_2()
                .border_color(self.theme.colors.background1.to_gpui())
                .bg(badge_color.to_gpui())
                .role(gpui::Role::Status)
                .aria_label(presence_label(status));
            if out_of_office {
                badge = badge
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(badge_size * 0.65))
                    .text_color(self.theme.colors.background1.to_gpui())
                    .child("↗");
            }
            root = root.child(badge);
        }
        root.into_any_element()
    }
}

fn avatar_icon_size(size: f32) -> f32 {
    if size <= 16.0 {
        12.0
    } else if size <= 24.0 {
        16.0
    } else if size <= 40.0 {
        20.0
    } else if size <= 48.0 {
        24.0
    } else if size <= 56.0 {
        28.0
    } else if size <= 72.0 {
        32.0
    } else {
        48.0
    }
}

fn default_person_icon(size: f32, color: Color) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_end()
        .gap(px(size * 0.06))
        .pb(px(size * 0.12))
        .child(
            div()
                .size(px(size * 0.28))
                .rounded_full()
                .bg(color.to_gpui()),
        )
        .child(
            div()
                .w(px(size * 0.58))
                .h(px(size * 0.32))
                .rounded(px(size * 0.18))
                .bg(color.to_gpui()),
        )
        .into_any_element()
}

fn supported_avatar_size(requested: f32) -> f32 {
    const SIZES: [f32; 15] = [
        16.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 48.0, 56.0, 64.0, 72.0, 96.0, 120.0, 128.0, 128.0,
    ];
    SIZES
        .into_iter()
        .find(|size| *size >= requested.max(16.0))
        .unwrap_or(128.0)
}

fn avatar_font_size(size: f32) -> f32 {
    match size as u32 {
        16 | 20 => 10.0,
        24 | 28 | 32 => 12.0,
        36 | 40 => 14.0,
        48 => 16.0,
        56 | 64 => 20.0,
        72 | 96 => 24.0,
        _ => 28.0,
    }
}

fn initials(name: Option<&str>, first_only: bool) -> String {
    let Some(name) = name else {
        return String::new();
    };
    let mut cleaned = String::new();
    let mut depth = 0_i32;
    for ch in name.chars() {
        if matches!(ch, '(' | '[' | '{') {
            depth += 1;
            continue;
        }
        if matches!(ch, ')' | ']' | '}') {
            depth = (depth - 1).max(0);
            continue;
        }
        if depth == 0
            && !ch.is_control()
            && !ch.is_ascii_punctuation()
            && !('\u{0250}'..='\u{036f}').contains(&ch)
        {
            cleaned.push(ch);
        }
    }
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty()
        || looks_like_phone_number(&cleaned)
        || starts_unsupported_script(&cleaned)
    {
        return String::new();
    }
    let words: Vec<_> = cleaned.split(' ').collect();
    let mut output = words
        .first()
        .and_then(|word| word.chars().next())
        .map(char::to_uppercase)
        .map(|it| it.collect::<String>())
        .unwrap_or_default();
    if !first_only && (words.len() == 2 || words.len() == 3) {
        if let Some(ch) = words.last().and_then(|word| word.chars().next()) {
            output.extend(ch.to_uppercase());
        }
    }
    output
}

fn looks_like_phone_number(name: &str) -> bool {
    let trimmed = name.trim();
    let has_digit = trimmed.chars().any(|ch| ch.is_ascii_digit());
    has_digit
        && trimmed
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch.is_ascii_whitespace() || matches!(ch, 'x' | 'X'))
}

fn starts_unsupported_script(name: &str) -> bool {
    let Some(ch) = name.chars().next() else {
        return false;
    };
    matches!(ch as u32,
        0x0600..=0x06ff | 0x0750..=0x077f | 0x08a0..=0x08ff |
        0x1100..=0x11ff | 0x3130..=0x318f | 0xa960..=0xa97f |
        0xac00..=0xd7af | 0xd7b0..=0xd7ff | 0x3040..=0x309f |
        0x30a0..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff)
}

fn avatar_colors(color: AvatarColor, key: Option<&str>, theme: ResolvedTheme) -> (Color, Color) {
    match color {
        AvatarColor::Neutral => (theme.colors.background3, theme.colors.foreground2),
        AvatarColor::Brand => (
            theme.colors.brand_background,
            theme.colors.foreground_on_brand,
        ),
        AvatarColor::Named(named) => named_avatar_colors(named, theme),
        AvatarColor::Colorful => {
            const COLORS: [AvatarNamedColor; 30] = [
                AvatarNamedColor::DarkRed,
                AvatarNamedColor::Cranberry,
                AvatarNamedColor::Red,
                AvatarNamedColor::Pumpkin,
                AvatarNamedColor::Peach,
                AvatarNamedColor::Marigold,
                AvatarNamedColor::Gold,
                AvatarNamedColor::Brass,
                AvatarNamedColor::Brown,
                AvatarNamedColor::Forest,
                AvatarNamedColor::Seafoam,
                AvatarNamedColor::DarkGreen,
                AvatarNamedColor::LightTeal,
                AvatarNamedColor::Teal,
                AvatarNamedColor::Steel,
                AvatarNamedColor::Blue,
                AvatarNamedColor::RoyalBlue,
                AvatarNamedColor::Cornflower,
                AvatarNamedColor::Navy,
                AvatarNamedColor::Lavender,
                AvatarNamedColor::Purple,
                AvatarNamedColor::Grape,
                AvatarNamedColor::Lilac,
                AvatarNamedColor::Pink,
                AvatarNamedColor::Magenta,
                AvatarNamedColor::Plum,
                AvatarNamedColor::Beige,
                AvatarNamedColor::Mink,
                AvatarNamedColor::Platinum,
                AvatarNamedColor::Anchor,
            ];
            let mut hash = 0_i32;
            let units: Vec<u16> = key.unwrap_or("").encode_utf16().collect();
            for (index, unit) in units.into_iter().enumerate().rev() {
                let shift = index % 8;
                let unit = i32::from(unit);
                hash ^= (unit << shift) + (unit >> (8 - shift));
            }
            named_avatar_colors(COLORS[hash.unsigned_abs() as usize % COLORS.len()], theme)
        }
    }
}

fn named_avatar_colors(color: AvatarNamedColor, theme: ResolvedTheme) -> (Color, Color) {
    use AvatarNamedColor::*;
    let token_prefix = match color {
        DarkRed => "DarkRed",
        Cranberry => "Cranberry",
        Red => "Red",
        Pumpkin => "Pumpkin",
        Peach => "Peach",
        Marigold => "Marigold",
        Gold => "Gold",
        Brass => "Brass",
        Brown => "Brown",
        Forest => "Forest",
        Seafoam => "Seafoam",
        DarkGreen => "DarkGreen",
        LightTeal => "LightTeal",
        Teal => "Teal",
        Steel => "Steel",
        Blue => "Blue",
        RoyalBlue => "RoyalBlue",
        Cornflower => "Cornflower",
        Navy => "Navy",
        Lavender => "Lavender",
        Purple => "Purple",
        Grape => "Grape",
        Lilac => "Lilac",
        Pink => "Pink",
        Magenta => "Magenta",
        Plum => "Plum",
        Beige => "Beige",
        Mink => "Mink",
        Platinum => "Platinum",
        Anchor => "Anchor",
    };
    let upstream_theme = match theme.id {
        ThemeId::FluentDefaultLight | ThemeId::Light | ThemeId::Classic => {
            crate::upstream::UpstreamTheme::WebLight
        }
        ThemeId::FluentDefaultDark | ThemeId::Dark | ThemeId::HighContrast => {
            crate::upstream::UpstreamTheme::WebDark
        }
    };
    let background = crate::upstream::value(
        upstream_theme,
        &format!("colorPalette{token_prefix}Background2"),
    )
    .and_then(Color::parse_hex)
    .unwrap_or(theme.colors.background3);
    let foreground = crate::upstream::value(
        upstream_theme,
        &format!("colorPalette{token_prefix}Foreground2"),
    )
    .and_then(Color::parse_hex)
    .unwrap_or(theme.colors.foreground2);
    (background, foreground)
}

fn avatar_presence_size(size: f32) -> f32 {
    if size >= 96.0 {
        28.0
    } else if size >= 64.0 {
        20.0
    } else if size >= 56.0 {
        16.0
    } else if size >= 40.0 {
        12.0
    } else if size >= 28.0 {
        10.0
    } else {
        6.0
    }
}

fn presence_color(status: crate::components::PresenceStatus, theme: ResolvedTheme) -> Color {
    use crate::components::PresenceStatus::*;
    match status {
        Available => theme.product.presence_online,
        Busy | DoNotDisturb | Blocked => theme.product.presence_busy,
        Away => theme.product.presence_away,
        OutOfOffice => super::display::token_color(
            theme,
            "colorPaletteBerryForeground2",
            theme.colors.foreground2,
        ),
        Offline | Unknown => theme.colors.foreground3,
    }
}

fn presence_label(status: crate::components::PresenceStatus) -> &'static str {
    use crate::components::PresenceStatus::*;
    match status {
        Available => "available",
        Busy => "busy",
        DoNotDisturb => "do not disturb",
        Away => "away",
        Offline => "offline",
        OutOfOffice => "out of office",
        Blocked => "blocked",
        Unknown => "unknown",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarGroupLayout {
    #[default]
    Spread,
    Stack,
    Pie,
}

pub struct AvatarGroup {
    id: ElementId,
    avatars: Vec<Avatar>,
    size: f32,
    layout: AvatarGroupLayout,
    label: Option<SharedString>,
    theme: ResolvedTheme,
    max_inline_items: usize,
    overflow_open: bool,
    default_open: bool,
    trigger_focus: Option<FocusHandle>,
    surface_focus: Option<FocusHandle>,
    trigger_focus_in_subscription: Option<Subscription>,
    trigger_focus_out_subscription: Option<Subscription>,
    surface_focus_in_subscription: Option<Subscription>,
    surface_focus_out_subscription: Option<Subscription>,
    focus_was_inside: bool,
    last_rendered_open: bool,
    on_open_change: Option<Box<dyn FnMut(bool, &mut Window, &mut gpui::App) + 'static>>,
}

impl AvatarGroup {
    pub const KIND: super::ComponentKind = super::ComponentKind::AvatarGroup;

    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            avatars: Vec::new(),
            size: 32.0,
            layout: AvatarGroupLayout::Spread,
            label: None,
            theme,
            max_inline_items: 5,
            overflow_open: false,
            default_open: false,
            trigger_focus: None,
            surface_focus: None,
            trigger_focus_in_subscription: None,
            trigger_focus_out_subscription: None,
            surface_focus_in_subscription: None,
            surface_focus_out_subscription: None,
            focus_was_inside: false,
            last_rendered_open: false,
            on_open_change: None,
        }
    }
    pub fn avatar(mut self, avatar: Avatar) -> Self {
        self.avatars.push(avatar);
        self
    }
    pub fn avatars(mut self, avatars: impl IntoIterator<Item = Avatar>) -> Self {
        self.avatars.extend(avatars);
        self
    }
    pub fn size(mut self, size: f32) -> Self {
        self.size = supported_avatar_size(size);
        self
    }
    pub fn layout(mut self, layout: AvatarGroupLayout) -> Self {
        self.layout = layout;
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
    /// Maximum inline items, including the overflow control when present.
    pub fn max_inline_items(mut self, count: usize) -> Self {
        self.max_inline_items = count.max(2);
        self
    }
    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = open;
        self.overflow_open = open;
        self
    }

    pub fn on_overflow_open_change(
        mut self,
        listener: impl FnMut(bool, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Box::new(listener));
        self
    }

    fn set_overflow_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.overflow_open == open {
            return;
        }
        self.overflow_open = open;
        if let Some(listener) = &mut self.on_open_change {
            listener(open, window, cx);
        }
        cx.notify();
    }

    fn close_if_focus_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.overflow_open {
            return;
        }
        let focus_is_inside = self
            .trigger_focus
            .as_ref()
            .is_some_and(|handle| handle.contains_focused(window, cx))
            || self
                .surface_focus
                .as_ref()
                .is_some_and(|handle| handle.contains_focused(window, cx));
        if focus_is_inside {
            self.focus_was_inside = true;
        } else if self.focus_was_inside {
            self.focus_was_inside = false;
            self.set_overflow_open(false, window, cx);
        }
    }
}

impl Render for AvatarGroup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger_focus = self
            .trigger_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let surface_focus = self
            .surface_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.trigger_focus_in_subscription.is_none() {
            self.trigger_focus_in_subscription = Some(cx.on_focus_in(
                &trigger_focus,
                window,
                |this, _window, _cx| this.focus_was_inside = true,
            ));
            self.trigger_focus_out_subscription = Some(cx.on_focus_out(
                &trigger_focus,
                window,
                |this, _event, window, cx| this.close_if_focus_left(window, cx),
            ));
            self.surface_focus_in_subscription = Some(cx.on_focus_in(
                &surface_focus,
                window,
                |this, _window, _cx| this.focus_was_inside = true,
            ));
            self.surface_focus_out_subscription = Some(cx.on_focus_out(
                &surface_focus,
                window,
                |this, _event, window, cx| this.close_if_focus_left(window, cx),
            ));
        }
        let size = self.size;
        let layout = self.layout;
        let count = self.avatars.len();
        let (visible_indexes, overflow_indexes) = match layout {
            AvatarGroupLayout::Pie => {
                let visible = (0..count.min(3)).collect::<Vec<_>>();
                let overflow: Vec<usize> = (0..count).collect();
                (visible, overflow)
            }
            AvatarGroupLayout::Spread | AvatarGroupLayout::Stack => {
                let visible_count = if count > self.max_inline_items {
                    self.max_inline_items - 1
                } else {
                    count
                };
                let split = count.saturating_sub(visible_count);
                ((split..count).collect(), (0..split).collect())
            }
        };
        let theme = self.theme;
        let label = self.label.clone().unwrap_or_else(|| "People".into());
        let overflow_open = self.overflow_open && !overflow_indexes.is_empty();
        if overflow_open {
            if !self.last_rendered_open {
                window.focus(&surface_focus, cx);
                self.last_rendered_open = true;
            }
        } else {
            self.last_rendered_open = false;
            self.focus_was_inside = false;
        }
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .items_center()
            .role(gpui::Role::Group)
            .aria_label(label);

        if layout == AvatarGroupLayout::Pie {
            root = root
                .relative()
                .size(px(size))
                .rounded_full()
                .bg(theme.colors.stroke2.to_gpui());
            for (position, index) in visible_indexes.iter().copied().enumerate() {
                let mut avatar = self.avatars[index].clone();
                avatar.theme = theme;
                let avatar = avatar.size(size).render();
                let slice = match (visible_indexes.len(), position) {
                    (1, _) => div().absolute().inset_0().child(avatar),
                    (2, 0) => div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(size * 0.5))
                        .h(px(size))
                        .overflow_hidden()
                        .child(div().size(px(size)).child(avatar)),
                    (2, _) => div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .w(px(size * 0.5))
                        .h(px(size))
                        .overflow_hidden()
                        .child(
                            div()
                                .relative()
                                .left(px(-size * 0.5))
                                .size(px(size))
                                .child(avatar),
                        ),
                    (_, 0) => div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(size * 0.5))
                        .h(px(size))
                        .overflow_hidden()
                        .child(div().size(px(size)).child(avatar)),
                    (_, 1) => div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .w(px(size * 0.5))
                        .h(px(size * 0.5))
                        .overflow_hidden()
                        .child(
                            div()
                                .relative()
                                .left(px(-size * 0.5))
                                .size(px(size))
                                .child(avatar),
                        ),
                    (_, _) => div()
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .w(px(size * 0.5))
                        .h(px(size * 0.5))
                        .overflow_hidden()
                        .child(
                            div()
                                .relative()
                                .left(px(-size * 0.5))
                                .top(px(-size * 0.5))
                                .size(px(size))
                                .child(avatar),
                        ),
                };
                root = root.child(slice);
            }
            if !overflow_indexes.is_empty() {
                root = root.child(
                    div()
                        .id("fluent-avatar-group-overflow-trigger")
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .role(gpui::Role::Button)
                        .aria_label("View people")
                        .aria_expanded(overflow_open)
                        .focusable()
                        .tab_stop(true)
                        .on_click(cx.listener({
                            let trigger_focus = trigger_focus.clone();
                            let surface_focus = surface_focus.clone();
                            move |this, _, window, cx| {
                                let open = !this.overflow_open;
                                this.set_overflow_open(open, window, cx);
                                if this.overflow_open {
                                    window.focus(&surface_focus, cx);
                                } else {
                                    window.focus(&trigger_focus, cx);
                                }
                            }
                        })),
                );
            }
        } else {
            for (position, index) in visible_indexes.iter().copied().enumerate() {
                let mut avatar = self.avatars[index].clone();
                avatar.theme = theme;
                let overlap = match layout {
                    AvatarGroupLayout::Spread => 0.0,
                    AvatarGroupLayout::Stack => -avatar_group_stack_overlap(size),
                    AvatarGroupLayout::Pie => 0.0,
                };
                root = root.child(
                    div()
                        .ml(px(if position == 0 { 0.0 } else { overlap }))
                        .when(layout == AvatarGroupLayout::Stack, |avatar| {
                            avatar
                                .border_2()
                                .border_color(theme.colors.background1.to_gpui())
                                .rounded_full()
                        })
                        .child(avatar.size(size).render()),
                );
            }
            if !overflow_indexes.is_empty() {
                let overflow_count = overflow_indexes.len();
                root = root.child(
                    div()
                        .id("fluent-avatar-group-overflow-trigger")
                        .ml(px(-avatar_group_stack_overlap(size)))
                        .size(px(size))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_2()
                        .border_color(theme.colors.background1.to_gpui())
                        .bg(theme.colors.background2.to_gpui())
                        .text_color(theme.colors.foreground1.to_gpui())
                        .text_size(px(if size < 24.0 { 10.0 } else { 12.0 }))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .role(gpui::Role::Button)
                        .aria_label(format!("View {overflow_count} more people"))
                        .aria_expanded(overflow_open)
                        .focusable()
                        .tab_stop(true)
                        .on_click(cx.listener({
                            let trigger_focus = trigger_focus.clone();
                            let surface_focus = surface_focus.clone();
                            move |this, _, window, cx| {
                                let open = !this.overflow_open;
                                this.set_overflow_open(open, window, cx);
                                if this.overflow_open {
                                    window.focus(&surface_focus, cx);
                                } else {
                                    window.focus(&trigger_focus, cx);
                                }
                            }
                        }))
                        .child(if size < 24.0 {
                            SharedString::from("···")
                        } else if overflow_count > 99 {
                            SharedString::from("99+")
                        } else {
                            SharedString::from(format!("+{overflow_count}"))
                        }),
                );
            }
        }

        if overflow_open {
            let mut list = div()
                .id("fluent-avatar-group-overflow")
                .flex()
                .flex_col()
                .gap(px(Spacing::SMALL))
                .min_w(px(220.0))
                .role(gpui::Role::List)
                .aria_label("More people");
            for index in overflow_indexes {
                let avatar = self.avatars[index].clone();
                let name = avatar
                    .name
                    .clone()
                    .or(avatar.initials.clone())
                    .unwrap_or_else(|| "Person".into());
                list = list.child(
                    div()
                        .id(format!("fluent-avatar-group-overflow-item-{index}"))
                        .flex()
                        .items_center()
                        .gap(px(Spacing::SMALL))
                        .role(gpui::Role::ListItem)
                        .child(avatar.size(24.0).render())
                        .child(name),
                );
            }
            let surface = div()
                .id("fluent-avatar-group-overflow-surface")
                .absolute()
                .top(px(size + Spacing::XS))
                .left_0()
                .min_w(px(220.0))
                .p(px(Spacing::SMALL))
                .rounded_md()
                .border_1()
                .border_color(theme.colors.stroke2.to_gpui())
                .bg(theme.colors.background1.to_gpui())
                .shadow(Elevation::Level8.gpui_shadows(&theme))
                .role(gpui::Role::Dialog)
                .aria_label("Overflow")
                .focusable()
                .tab_stop(true)
                .track_focus(&surface_focus)
                .child(list);
            root = root.child(surface);
            root = root
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    this.focus_was_inside = false;
                    this.set_overflow_open(false, window, cx);
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key.eq_ignore_ascii_case("escape") {
                        cx.stop_propagation();
                        this.focus_was_inside = false;
                        this.set_overflow_open(false, window, cx);
                        if let Some(trigger_focus) = &this.trigger_focus {
                            window.focus(trigger_focus, cx);
                        }
                    }
                }));
        }
        root
    }
}

fn avatar_group_stack_overlap(size: f32) -> f32 {
    if size < 24.0 {
        2.0
    } else if size < 32.0 {
        4.0
    } else if size < 48.0 {
        8.0
    } else if size < 96.0 {
        12.0
    } else {
        16.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PersonaSize {
    ExtraSmall,
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
    Huge,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PersonaTextPosition {
    #[default]
    After,
    Before,
    Below,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PersonaTextAlignment {
    #[default]
    Start,
    Center,
}

pub struct Persona {
    name: Option<SharedString>,
    primary: Option<SharedString>,
    secondary: Option<SharedString>,
    tertiary: Option<SharedString>,
    quaternary: Option<SharedString>,
    avatar: Option<Avatar>,
    presence: Option<crate::components::PresenceStatus>,
    presence_only: bool,
    size: PersonaSize,
    position: PersonaTextPosition,
    alignment: PersonaTextAlignment,
    theme: ResolvedTheme,
}

impl Persona {
    pub const KIND: super::ComponentKind = super::ComponentKind::Persona;

    pub fn new(name: impl Into<SharedString>, theme: ResolvedTheme) -> Self {
        Self {
            name: Some(name.into()),
            primary: None,
            secondary: None,
            tertiary: None,
            quaternary: None,
            avatar: None,
            presence: None,
            presence_only: false,
            size: PersonaSize::Medium,
            position: PersonaTextPosition::After,
            alignment: PersonaTextAlignment::Start,
            theme,
        }
    }
    pub fn primary_text(mut self, value: impl Into<SharedString>) -> Self {
        self.primary = Some(value.into());
        self
    }
    pub fn secondary_text(mut self, value: impl Into<SharedString>) -> Self {
        self.secondary = Some(value.into());
        self
    }
    pub fn tertiary_text(mut self, value: impl Into<SharedString>) -> Self {
        self.tertiary = Some(value.into());
        self
    }
    pub fn quaternary_text(mut self, value: impl Into<SharedString>) -> Self {
        self.quaternary = Some(value.into());
        self
    }
    pub fn avatar(mut self, avatar: Avatar) -> Self {
        self.avatar = Some(avatar);
        self
    }
    pub fn presence(mut self, status: crate::components::PresenceStatus) -> Self {
        self.presence = Some(status);
        self
    }
    pub fn presence_only(mut self, value: bool) -> Self {
        self.presence_only = value;
        self
    }
    pub fn size(mut self, size: PersonaSize) -> Self {
        self.size = size;
        self
    }
    pub fn text_position(mut self, position: PersonaTextPosition) -> Self {
        self.position = position;
        self
    }
    pub fn text_alignment(mut self, alignment: PersonaTextAlignment) -> Self {
        self.alignment = alignment;
        self
    }
    pub fn render(self) -> AnyElement {
        let (avatar_size, text_size, presence_size) = match self.size {
            PersonaSize::ExtraSmall => (20.0, 12.0, 8.0),
            PersonaSize::Small => (28.0, 12.0, 10.0),
            PersonaSize::Medium => (32.0, 14.0, 12.0),
            PersonaSize::Large => (36.0, 16.0, 16.0),
            PersonaSize::ExtraLarge => (40.0, 20.0, 20.0),
            PersonaSize::Huge => (56.0, 24.0, 20.0),
        };
        let coin = if self.presence_only {
            let status = self
                .presence
                .unwrap_or(crate::components::PresenceStatus::Unknown);
            div()
                .id("fluent-persona-presence")
                .size(px(presence_size))
                .rounded_full()
                .bg(presence_color(status, self.theme).to_gpui())
                .role(gpui::Role::Status)
                .aria_label(presence_label(status))
                .into_any_element()
        } else {
            let mut avatar = self
                .avatar
                .unwrap_or_else(|| {
                    Avatar::new(self.theme)
                        .name(self.name.clone().unwrap_or_else(|| "Person".into()))
                })
                .size(avatar_size);
            if avatar.presence.is_none() {
                if let Some(status) = self.presence {
                    avatar = avatar.presence(status);
                }
            }
            avatar.render()
        };
        // Keep the GPUI element owned once; render position only decides its container ordering.
        let root_label = self.name.clone().unwrap_or_else(|| "Person".into());
        let has_text = self.primary.is_some()
            || self.name.is_some()
            || self.secondary.is_some()
            || self.tertiary.is_some()
            || self.quaternary.is_some();
        let alignment = self.alignment;
        let mut text = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .when(alignment == PersonaTextAlignment::Center, |text| {
                text.items_center()
            })
            .when(alignment == PersonaTextAlignment::Start, |text| {
                text.items_start()
            });
        if let Some(primary) = self.primary.or(self.name.clone()) {
            text = text.child(
                div()
                    .text_size(px(text_size))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(self.theme.colors.foreground1.to_gpui())
                    .child(primary),
            );
        }
        for line in [self.secondary, self.tertiary, self.quaternary]
            .into_iter()
            .flatten()
        {
            text = text.child(
                div()
                    .text_size(px((text_size - 2.0).max(11.0)))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(line),
            );
        }
        let position = self.position;
        let mut root = div()
            .id("fluent-persona")
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .role(gpui::Role::Group)
            .aria_label(root_label);
        if position == PersonaTextPosition::Below {
            root = root.flex_col().items_start();
        }
        if has_text && position == PersonaTextPosition::Before {
            root = root.child(text).child(coin);
        } else if has_text && position == PersonaTextPosition::After {
            root = root.child(coin).child(text);
        } else if has_text {
            root = root.child(coin).child(text);
        } else {
            root = root.child(coin);
        }
        root.into_any_element()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardAppearance {
    #[default]
    Filled,
    FilledAlternative,
    Outline,
    Subtle,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardOrientation {
    #[default]
    Vertical,
    Horizontal,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardSize {
    Small,
    #[default]
    Medium,
    Large,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardFocusMode {
    #[default]
    Off,
    NoTab,
    TabExit,
    TabOnly,
}

type CardClick = dyn FnMut(&ClickEvent, &mut Window, &mut App) + 'static;
type CardSelection = dyn FnMut(bool, &mut Window, &mut App) + 'static;

pub struct Card {
    id: ElementId,
    theme: ResolvedTheme,
    children: Vec<AnyElement>,
    appearance: CardAppearance,
    orientation: CardOrientation,
    size: CardSize,
    focus_mode: Option<CardFocusMode>,
    checkbox: Option<AnyElement>,
    floating_action: Option<AnyElement>,
    select_focus_handle: Option<gpui::FocusHandle>,
    select_focus_subscription: Option<gpui::Subscription>,
    select_blur_subscription: Option<gpui::Subscription>,
    selection_root_focus_handle: Option<gpui::FocusHandle>,
    select_focused: bool,
    group_focus_handle: Option<gpui::FocusHandle>,
    group_blur_subscription: Option<gpui::Subscription>,
    group_active: bool,
    selected: Option<bool>,
    default_selected: Option<bool>,
    current_selected: bool,
    disabled: bool,
    on_click: Option<Box<CardClick>>,
    on_selection_change: Option<Box<CardSelection>>,
}

impl Card {
    pub const KIND: super::ComponentKind = super::ComponentKind::Card;

    pub fn new(id: impl Into<ElementId>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            children: Vec::new(),
            appearance: CardAppearance::Filled,
            orientation: CardOrientation::Vertical,
            size: CardSize::Medium,
            focus_mode: None,
            checkbox: None,
            floating_action: None,
            select_focus_handle: None,
            select_focus_subscription: None,
            select_blur_subscription: None,
            selection_root_focus_handle: None,
            select_focused: false,
            group_focus_handle: None,
            group_blur_subscription: None,
            group_active: false,
            selected: None,
            default_selected: None,
            current_selected: false,
            disabled: false,
            on_click: None,
            on_selection_change: None,
        }
    }
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
    pub fn children(mut self, children: impl IntoIterator<Item = AnyElement>) -> Self {
        self.children.extend(children);
        self
    }
    pub fn appearance(mut self, value: CardAppearance) -> Self {
        self.appearance = value;
        self
    }
    pub fn orientation(mut self, value: CardOrientation) -> Self {
        self.orientation = value;
        self
    }
    pub fn size(mut self, value: CardSize) -> Self {
        self.size = value;
        self
    }
    pub fn focus_mode(mut self, value: CardFocusMode) -> Self {
        self.focus_mode = Some(value);
        self
    }
    /// Replaces the selectable card's default, visually hidden checkbox slot.
    pub fn checkbox(mut self, checkbox: impl IntoElement) -> Self {
        self.checkbox = Some(checkbox.into_any_element());
        self
    }
    /// Adds the optional action control positioned at the card's upper right.
    /// Fluent uses this slot instead of rendering the default checkbox.
    pub fn floating_action(mut self, action: impl IntoElement) -> Self {
        self.floating_action = Some(action.into_any_element());
        self
    }
    pub fn selected(mut self, value: bool) -> Self {
        self.selected = Some(value);
        self.current_selected = value;
        self
    }
    pub fn default_selected(mut self, value: bool) -> Self {
        self.default_selected = Some(value);
        self.current_selected = value;
        self
    }
    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }
    pub fn on_click(
        mut self,
        callback: impl FnMut(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(callback));
        self
    }
    pub fn on_selection_change(
        mut self,
        callback: impl FnMut(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection_change = Some(Box::new(callback));
        self
    }

    fn toggle_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled || self.selected.is_some() && self.on_selection_change.is_none() {
            return;
        }
        self.current_selected = !self.current_selected;
        if let Some(callback) = &mut self.on_selection_change {
            callback(self.current_selected, window, cx);
        }
        cx.notify();
    }

    fn selectable(&self) -> bool {
        self.selected.is_some()
            || self.default_selected.is_some()
            || self.on_selection_change.is_some()
    }

    fn selection_action_restricted(&self, window: &Window, cx: &App) -> bool {
        let Some(card_focus) = &self.selection_root_focus_handle else {
            return false;
        };
        if !card_focus.contains_focused(window, cx) || card_focus.is_focused(window) {
            return false;
        }
        // The built-in checkbox is the selection control itself, so its
        // activation must continue to reach the card selection handler.
        !self
            .select_focus_handle
            .as_ref()
            .is_some_and(|checkbox| checkbox.is_focused(window))
    }

    fn focus_first_child(
        handle: &gpui::FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        window.focus(handle, cx);
        window.focus_next(cx);
        let entered = handle.contains_focused(window, cx) && !handle.is_focused(window);
        if !entered {
            window.focus(handle, cx);
        }
        entered
    }

    fn focus_last_child(
        handle: &gpui::FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !Self::focus_first_child(handle, window, cx) {
            return false;
        }
        // Walk forward to the first stop after this card, then return one stop
        // to land on the final focusable child. The cap protects against a
        // malformed focus tree that cycles without exposing an outside stop.
        for _ in 0..128 {
            window.focus_next(cx);
            if !handle.contains_focused(window, cx) {
                window.focus_prev(cx);
                return handle.contains_focused(window, cx) && !handle.is_focused(window);
            }
            if handle.is_focused(window) {
                window.focus_prev(cx);
                return handle.contains_focused(window, cx) && !handle.is_focused(window);
            }
        }
        handle.contains_focused(window, cx) && !handle.is_focused(window)
    }

    fn handle_group_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let focus_mode = self.focus_mode.unwrap_or(if self.on_click.is_some() {
            CardFocusMode::NoTab
        } else {
            CardFocusMode::Off
        });
        let Some(handle) = self.group_focus_handle.clone() else {
            if self.selectable() && event.keystroke.key.eq_ignore_ascii_case("enter") {
                if !self.selection_action_restricted(window, cx) {
                    self.toggle_selection(window, cx);
                    cx.stop_propagation();
                }
            }
            return;
        };
        let key = event.keystroke.key.to_ascii_lowercase();

        if self.selectable() && key == "enter" {
            if !self.selection_action_restricted(window, cx) {
                self.toggle_selection(window, cx);
                cx.stop_propagation();
            }
            return;
        }

        if key == "enter"
            && handle.is_focused(window)
            && matches!(focus_mode, CardFocusMode::NoTab | CardFocusMode::TabExit)
        {
            self.group_active = Self::focus_first_child(&handle, window, cx);
            cx.stop_propagation();
            return;
        }

        if key == "escape" && self.group_active && handle.contains_focused(window, cx) {
            self.group_active = false;
            window.focus(&handle, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if key != "tab" || focus_mode == CardFocusMode::Off || focus_mode == CardFocusMode::TabOnly
        {
            return;
        }

        if !self.group_active && handle.is_focused(window) {
            // Limited groupers keep their children out of sequential Tab until
            // Enter opens the group. Skip those child stops from the surface.
            for _ in 0..128 {
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                if !handle.contains_focused(window, cx) || handle.is_focused(window) {
                    break;
                }
            }
            cx.stop_propagation();
            return;
        }

        if self.group_active && handle.contains_focused(window, cx) {
            if event.keystroke.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if handle.contains_focused(window, cx) {
                cx.stop_propagation();
                return;
            }

            if focus_mode == CardFocusMode::NoTab {
                self.group_active = if event.keystroke.modifiers.shift {
                    Self::focus_last_child(&handle, window, cx)
                } else {
                    Self::focus_first_child(&handle, window, cx)
                };
            } else {
                self.group_active = false;
            }
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let (padding, radius) = match self.size {
            CardSize::Small => (8.0, Radius::SMALL),
            CardSize::Medium => (12.0, Radius::MEDIUM),
            CardSize::Large => (16.0, Radius::LARGE),
        };
        let (background, border) = match self.appearance {
            CardAppearance::Filled => (colors.background1, Color::TRANSPARENT),
            CardAppearance::FilledAlternative => (colors.background2, Color::TRANSPARENT),
            CardAppearance::Outline => (Color::TRANSPARENT, colors.stroke1),
            CardAppearance::Subtle => (colors.background2, Color::TRANSPARENT),
        };
        let selectable = self.selectable();
        // React's `interactive` state is derived from pointer event props. A
        // selectable card gets its visual treatment separately and is not a
        // focusable groupper itself; its checkbox slot owns keyboard focus.
        let interactive = self.on_click.is_some() && !self.disabled;
        let focus_mode = self.focus_mode.unwrap_or(if interactive {
            CardFocusMode::NoTab
        } else {
            CardFocusMode::Off
        });
        let selected = self.selected.unwrap_or(self.current_selected);
        let card_theme = self.theme;
        let should_focus_group = !self.disabled && !selectable && focus_mode != CardFocusMode::Off;
        let group_focus_handle = if should_focus_group {
            let handle = self
                .group_focus_handle
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            if self.group_blur_subscription.is_none() {
                let blur_handle = handle.clone();
                self.group_blur_subscription =
                    Some(cx.on_blur(&handle, window, move |this, window, cx| {
                        if !blur_handle.contains_focused(window, cx) && this.group_active {
                            this.group_active = false;
                            cx.notify();
                        }
                    }));
            }
            Some(handle)
        } else {
            None
        };
        let has_default_checkbox =
            selectable && self.checkbox.is_none() && self.floating_action.is_none();
        let selection_root_focus_handle = if selectable {
            Some(
                self.selection_root_focus_handle
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone(),
            )
        } else {
            None
        };
        let checkbox_focus_handle = if has_default_checkbox {
            let focus_handle = self
                .select_focus_handle
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            if self.select_focus_subscription.is_none() {
                self.select_focus_subscription =
                    Some(cx.on_focus(&focus_handle, window, |this, _, cx| {
                        this.select_focused = true;
                        cx.notify();
                    }));
            }
            if self.select_blur_subscription.is_none() {
                self.select_blur_subscription =
                    Some(cx.on_blur(&focus_handle, window, |this, _, cx| {
                        this.select_focused = false;
                        cx.notify();
                    }));
            }
            Some(focus_handle)
        } else {
            None
        };
        let mut root = div()
            .id(self.id.clone())
            .flex()
            .gap(px(padding))
            .p(px(padding))
            .rounded(px(radius))
            .relative()
            .overflow_hidden()
            .border(if self.select_focused {
                px(2.0)
            } else {
                px(1.0)
            })
            .border_color(if selected || self.select_focused {
                colors.focus_stroke.to_gpui()
            } else {
                border.to_gpui()
            })
            .bg(if selected {
                colors.background1_selected.to_gpui()
            } else {
                background.to_gpui()
            })
            .text_color(if self.disabled {
                colors.foreground_disabled.to_gpui()
            } else {
                colors.foreground1.to_gpui()
            })
            .role(gpui::Role::Group)
            .children(self.children.drain(..));
        if matches!(
            self.appearance,
            CardAppearance::Filled | CardAppearance::FilledAlternative
        ) && !self.disabled
        {
            root = root.shadow(Elevation::Level4.gpui_shadows(&card_theme));
        }
        root = match self.orientation {
            CardOrientation::Vertical => root.flex_col(),
            CardOrientation::Horizontal => root.flex_row().items_center(),
        };
        if should_focus_group {
            if let Some(handle) = group_focus_handle.as_ref() {
                root = root
                    .focusable()
                    .tab_stop(true)
                    .track_focus(handle)
                    .focus_visible(move |style| {
                        style.border_2().border_color(colors.focus_stroke.to_gpui())
                    });
            }
        }
        if let Some(handle) = selection_root_focus_handle.as_ref() {
            root = root.track_focus(handle);
        }
        if (interactive || selectable) && !self.disabled {
            let (hover_background, pressed_background) = match self.appearance {
                CardAppearance::Filled => (colors.background1_hover, colors.background1_pressed),
                CardAppearance::FilledAlternative | CardAppearance::Subtle => {
                    (colors.background2_hover, colors.background2_pressed)
                }
                CardAppearance::Outline => (Color::TRANSPARENT, Color::TRANSPARENT),
            };
            root = root.hover(move |style| style.bg(hover_background.to_gpui()));
            if matches!(
                self.appearance,
                CardAppearance::Filled | CardAppearance::FilledAlternative
            ) {
                root = root
                    .hover(move |style| style.shadow(Elevation::Level8.gpui_shadows(&card_theme)));
            }
            root = root.active(move |style| style.bg(pressed_background.to_gpui()));
            if selectable {
                root = root.on_click(cx.listener(|this, event, window, cx| {
                    if let Some(callback) = &mut this.on_click {
                        callback(event, window, cx);
                    }
                    if !this.selection_action_restricted(window, cx) {
                        this.toggle_selection(window, cx);
                    }
                }));
            } else {
                root = root.on_click(cx.listener(|this, event, window, cx| {
                    if let Some(callback) = &mut this.on_click {
                        callback(event, window, cx);
                    }
                }));
            }
        }
        root = root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.handle_group_key(event, window, cx);
        }));

        // React renders an accessible native checkbox for selectable cards
        // unless a floating action is supplied. It is visually hidden because
        // the whole card surface is the pointer target, but remains reachable
        // by keyboard and reports the selected state to accessibility APIs.
        if selectable && self.floating_action.is_none() {
            if let Some(checkbox) = self.checkbox.take() {
                root = root.child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(0.0))
                        .w(px(1.0))
                        .h(px(1.0))
                        .opacity(0.0)
                        .overflow_hidden()
                        .child(checkbox),
                );
            } else {
                let mut checkbox = div()
                    .id((self.id.clone(), "checkbox"))
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .w(px(1.0))
                    .h(px(1.0))
                    .opacity(0.0)
                    .overflow_hidden()
                    .role(gpui::Role::CheckBox)
                    .aria_label("Select card")
                    .aria_toggled(if selected {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    });
                if !self.disabled {
                    checkbox = checkbox.focusable().tab_stop(true);
                }
                if let Some(focus_handle) = checkbox_focus_handle.as_ref() {
                    checkbox = checkbox.track_focus(focus_handle);
                }
                if !self.disabled {
                    checkbox = checkbox.on_key_down(cx.listener(
                        |this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key.eq_ignore_ascii_case("space") {
                                cx.stop_propagation();
                                this.toggle_selection(window, cx);
                            }
                        },
                    ));
                }
                root = root.child(checkbox);
            }
        }

        if let Some(action) = self.floating_action.take() {
            root = root.child(div().absolute().top(px(4.0)).right(px(4.0)).child(action));
        }
        root
    }
}

pub struct CardHeader {
    image: Option<AnyElement>,
    header: Option<AnyElement>,
    description: Option<AnyElement>,
    action: Option<AnyElement>,
    theme: ResolvedTheme,
}
impl CardHeader {
    pub const KIND: super::ComponentKind = super::ComponentKind::CardHeader;

    pub fn new(theme: ResolvedTheme) -> Self {
        Self {
            image: None,
            header: None,
            description: None,
            action: None,
            theme,
        }
    }
    pub fn image(mut self, content: impl IntoElement) -> Self {
        self.image = Some(content.into_any_element());
        self
    }
    pub fn header(mut self, content: impl IntoElement) -> Self {
        self.header = Some(content.into_any_element());
        self
    }
    pub fn description(mut self, content: impl IntoElement) -> Self {
        self.description = Some(content.into_any_element());
        self
    }
    pub fn action(mut self, content: impl IntoElement) -> Self {
        self.action = Some(content.into_any_element());
        self
    }
    pub fn render(self) -> AnyElement {
        let mut root = div()
            .id("fluent-card-header")
            .flex()
            .items_start()
            .gap(px(Spacing::SMALL));
        if let Some(image) = self.image {
            root = root.child(image);
        }
        let mut text = div().flex().flex_col().flex_1().gap(px(Spacing::XXS));
        if let Some(header) = self.header {
            text = text.child(header);
        }
        if let Some(description) = self.description {
            text = text.child(
                div()
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(description),
            );
        }
        root = root.child(text);
        if let Some(action) = self.action {
            root = root.child(action);
        }
        root.into_any_element()
    }
}

pub struct CardFooter {
    content: Option<AnyElement>,
    action: Option<AnyElement>,
}
impl CardFooter {
    pub const KIND: super::ComponentKind = super::ComponentKind::CardFooter;

    pub fn new() -> Self {
        Self {
            content: None,
            action: None,
        }
    }
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
    pub fn render(self) -> AnyElement {
        let mut root = div()
            .id("fluent-card-footer")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(Spacing::SMALL));
        if let Some(content) = self.content {
            root = root.child(content);
        }
        if let Some(action) = self.action {
            root = root.child(action);
        }
        root.into_any_element()
    }
}

pub struct CardPreview {
    content: AnyElement,
    logo: Option<AnyElement>,
    height: f32,
}
impl CardPreview {
    pub const KIND: super::ComponentKind = super::ComponentKind::CardPreview;

    pub fn new(content: impl IntoElement) -> Self {
        Self {
            content: content.into_any_element(),
            logo: None,
            height: 160.0,
        }
    }
    pub fn logo(mut self, logo: impl IntoElement) -> Self {
        self.logo = Some(logo.into_any_element());
        self
    }
    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(1.0);
        self
    }
    pub fn render(self) -> AnyElement {
        let mut root = div()
            .id("fluent-card-preview")
            .relative()
            .w_full()
            .h(px(self.height))
            .overflow_hidden()
            .child(self.content);
        if let Some(logo) = self.logo {
            root = root.child(
                div()
                    .absolute()
                    .right(px(Spacing::SMALL))
                    .bottom(px(Spacing::SMALL))
                    .child(logo),
            );
        }
        root.into_any_element()
    }
}
