//! Component-specific Fluent display controls. These views encode the
//! anatomy and state semantics of the upstream controls with their own APIs.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, Context, ElementId, Render, SharedString, Task,
    TimedTransformation, Transformation, Window, div, img, linear_color_stop, linear_gradient, px,
    relative, svg,
};

use crate::{
    Color, ResolvedTheme,
    foundations::{Spacing, TextRole},
};

use super::forms::{FieldControl, FieldControlContext, FieldValidationState};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeSize {
    Tiny,
    ExtraSmall,
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeIconPosition {
    #[default]
    Before,
    After,
}

enum BadgeIcon {
    Text(SharedString),
    View(Box<dyn Fn() -> gpui::AnyElement>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeAppearance {
    #[default]
    Filled,
    Outline,
    Ghost,
    Tint,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeShape {
    Rounded,
    #[default]
    Circular,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeColor {
    Neutral,
    #[default]
    Brand,
    Danger,
    Important,
    Informative,
    Severe,
    Success,
    Warning,
    Subtle,
}

pub struct Badge {
    label: SharedString,
    theme: ResolvedTheme,
    size: BadgeSize,
    appearance: BadgeAppearance,
    shape: BadgeShape,
    color: BadgeColor,
    icon: Option<BadgeIcon>,
    icon_position: BadgeIconPosition,
}

impl Badge {
    pub const KIND: crate::components::ComponentKind = crate::components::ComponentKind::Badge;

    pub fn new(label: impl Into<SharedString>, theme: ResolvedTheme) -> Self {
        Self {
            label: label.into(),
            theme,
            size: BadgeSize::Medium,
            appearance: BadgeAppearance::Filled,
            shape: BadgeShape::Circular,
            color: BadgeColor::Brand,
            icon: None,
            icon_position: BadgeIconPosition::Before,
        }
    }

    pub fn icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(BadgeIcon::Text(icon.into()));
        self
    }

    pub fn icon_view(mut self, render: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.icon = Some(BadgeIcon::View(Box::new(render)));
        self
    }

    pub fn icon_position(mut self, position: BadgeIconPosition) -> Self {
        self.icon_position = position;
        self
    }

    pub fn size(mut self, size: BadgeSize) -> Self {
        self.size = size;
        self
    }

    pub fn appearance(mut self, appearance: BadgeAppearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn shape(mut self, shape: BadgeShape) -> Self {
        self.shape = shape;
        self
    }

    pub fn color(mut self, color: BadgeColor) -> Self {
        self.color = color;
        self
    }

    fn render_badge(&self) -> gpui::AnyElement {
        let (height, minimum_width, font, horizontal) = match self.size {
            BadgeSize::Tiny => (6.0, 6.0, 4.0, 0.0),
            BadgeSize::ExtraSmall => (10.0, 10.0, 6.0, 0.0),
            BadgeSize::Small => (16.0, 16.0, 12.0, Spacing::XS),
            BadgeSize::Medium => (20.0, 20.0, 12.0, Spacing::XS + Spacing::XXS),
            BadgeSize::Large => (24.0, 24.0, 16.0, Spacing::XS + Spacing::XXS),
            BadgeSize::ExtraLarge => (32.0, 32.0, 20.0, Spacing::S_NUDGE + Spacing::XXS),
        };
        let variants = badge_colors(self.color, self.theme);
        let (background, foreground, border) = match self.appearance {
            BadgeAppearance::Filled => (
                variants.filled_background,
                variants.filled_foreground,
                variants.filled_background,
            ),
            BadgeAppearance::Outline => (
                Color::TRANSPARENT,
                variants.outline_foreground,
                variants.outline_border,
            ),
            BadgeAppearance::Ghost => (
                Color::TRANSPARENT,
                variants.ghost_foreground,
                Color::TRANSPARENT,
            ),
            BadgeAppearance::Tint => (
                variants.tint_background,
                variants.tint_foreground,
                variants.tint_border,
            ),
        };
        let has_icon = self.icon.is_some();
        let icon_size = match self.size {
            BadgeSize::Tiny => 6.0,
            BadgeSize::ExtraSmall => 10.0,
            BadgeSize::Small => 12.0,
            BadgeSize::Medium => 16.0,
            BadgeSize::Large => 16.0,
            BadgeSize::ExtraLarge => 20.0,
        };
        let icon = self.icon.as_ref().map(|icon| {
            let mut element = div()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(icon_size));
            element = match icon {
                BadgeIcon::Text(icon) => element.child(icon.clone()),
                BadgeIcon::View(render) => element.child(render()),
            };
            element.into_any_element()
        });
        let icon_gap = if self.size == BadgeSize::ExtraLarge {
            Spacing::S_NUDGE
        } else {
            Spacing::XS
        };
        let mut root = div()
            .id("fluent-badge")
            .flex()
            .items_center()
            .justify_center()
            .when(has_icon, |element| element.gap(px(icon_gap)))
            .min_h(px(height))
            .min_w(px(minimum_width))
            .when(
                matches!(self.size, BadgeSize::Tiny | BadgeSize::ExtraSmall),
                |element| element.w(px(minimum_width)),
            )
            .px(px(horizontal))
            .border_1()
            .border_color(border.to_gpui())
            .bg(background.to_gpui())
            .text_color(foreground.to_gpui())
            .text_size(px(font))
            .font_weight(gpui::FontWeight::SEMIBOLD);
        match self.icon_position {
            BadgeIconPosition::Before => {
                if let Some(icon) = icon {
                    root = root.child(icon);
                }
                root = root.child(self.label.clone());
            }
            BadgeIconPosition::After => {
                root = root.child(self.label.clone());
                if let Some(icon) = icon {
                    root = root.child(icon);
                }
            }
        }
        root = match self.shape {
            BadgeShape::Circular => root.rounded_full(),
            BadgeShape::Rounded => root.rounded_md(),
            BadgeShape::Square => root.rounded_none(),
        };
        root.into_any_element()
    }
}

#[derive(Clone, Copy)]
struct BadgeColorVariants {
    filled_background: Color,
    filled_foreground: Color,
    outline_foreground: Color,
    outline_border: Color,
    ghost_foreground: Color,
    tint_background: Color,
    tint_foreground: Color,
    tint_border: Color,
}

fn badge_colors(color: BadgeColor, theme: ResolvedTheme) -> BadgeColorVariants {
    let c = theme.colors;
    let base = BadgeColorVariants {
        filled_background: c.brand_background,
        filled_foreground: c.foreground_on_brand,
        outline_foreground: c.brand_background,
        outline_border: c.brand_background,
        ghost_foreground: c.brand_background,
        tint_background: c.background2,
        tint_foreground: c.brand_background,
        tint_border: c.brand_background,
    };
    let use_tokens = |filled_background: &str,
                      filled_foreground: &str,
                      outline_foreground: &str,
                      outline_border: &str,
                      ghost_foreground: &str,
                      tint_background: &str,
                      tint_foreground: &str,
                      tint_border: &str| {
        BadgeColorVariants {
            filled_background: token_color(theme, filled_background, base.filled_background),
            filled_foreground: token_color(theme, filled_foreground, base.filled_foreground),
            outline_foreground: token_color(theme, outline_foreground, base.outline_foreground),
            outline_border: token_color(theme, outline_border, base.outline_border),
            ghost_foreground: token_color(theme, ghost_foreground, base.ghost_foreground),
            tint_background: token_color(theme, tint_background, base.tint_background),
            tint_foreground: token_color(theme, tint_foreground, base.tint_foreground),
            tint_border: token_color(theme, tint_border, base.tint_border),
        }
    };
    match color {
        BadgeColor::Brand => use_tokens(
            "colorBrandBackground",
            "colorNeutralForegroundOnBrand",
            "colorBrandForeground1",
            "colorBrandStroke1",
            "colorBrandForeground1",
            "colorBrandBackground2",
            "colorBrandForeground2",
            "colorBrandStroke2",
        ),
        BadgeColor::Danger => use_tokens(
            "colorPaletteRedBackground3",
            "colorNeutralForegroundOnBrand",
            "colorPaletteRedForeground3",
            "colorPaletteRedBorder2",
            "colorPaletteRedForeground3",
            "colorPaletteRedBackground1",
            "colorPaletteRedForeground1",
            "colorPaletteRedBorder1",
        ),
        BadgeColor::Important => use_tokens(
            "colorNeutralForeground1",
            "colorNeutralBackground1",
            "colorNeutralForeground3",
            "colorNeutralStrokeAccessible",
            "colorNeutralForeground1",
            "colorNeutralForeground3",
            "colorNeutralBackground1",
            "colorTransparentStroke",
        ),
        BadgeColor::Informative => use_tokens(
            "colorNeutralBackground5",
            "colorNeutralForeground3",
            "colorNeutralForeground3",
            "colorNeutralStroke2",
            "colorNeutralForeground3",
            "colorNeutralBackground4",
            "colorNeutralForeground3",
            "colorNeutralStroke2",
        ),
        BadgeColor::Severe => use_tokens(
            "colorPaletteDarkOrangeBackground3",
            "colorNeutralForegroundOnBrand",
            "colorPaletteDarkOrangeForeground3",
            "colorPaletteDarkOrangeBorder2",
            "colorPaletteDarkOrangeForeground3",
            "colorPaletteDarkOrangeBackground1",
            "colorPaletteDarkOrangeForeground1",
            "colorPaletteDarkOrangeBorder1",
        ),
        BadgeColor::Subtle => use_tokens(
            "colorNeutralBackground1",
            "colorNeutralForeground1",
            "colorNeutralForegroundStaticInverted",
            "colorNeutralStroke2",
            "colorNeutralForegroundStaticInverted",
            "colorNeutralBackground1",
            "colorNeutralForeground3",
            "colorNeutralStroke2",
        ),
        BadgeColor::Success => use_tokens(
            "colorPaletteGreenBackground3",
            "colorNeutralForegroundOnBrand",
            "colorPaletteGreenForeground3",
            "colorPaletteGreenBorder2",
            "colorPaletteGreenForeground3",
            "colorPaletteGreenBackground1",
            "colorPaletteGreenForeground1",
            "colorPaletteGreenBorder1",
        ),
        BadgeColor::Warning => use_tokens(
            "colorPaletteYellowBackground3",
            "colorNeutralForeground1Static",
            "colorPaletteYellowForeground2",
            "colorPaletteYellowBorder2",
            "colorPaletteYellowForeground2",
            "colorPaletteYellowBackground1",
            "colorPaletteYellowForeground1",
            "colorPaletteYellowBorder1",
        ),
        BadgeColor::Neutral => BadgeColorVariants {
            filled_background: c.background3,
            filled_foreground: c.foreground2,
            outline_foreground: c.foreground2,
            outline_border: c.stroke2,
            ghost_foreground: c.foreground2,
            tint_background: c.background2,
            tint_foreground: c.foreground2,
            tint_border: c.stroke2,
        },
    }
}

pub(super) fn token_color(theme: ResolvedTheme, token: &str, fallback: Color) -> Color {
    let upstream_theme = match theme.id {
        crate::ThemeId::FluentDefaultLight => crate::upstream::UpstreamTheme::WebLight,
        crate::ThemeId::FluentDefaultDark => crate::upstream::UpstreamTheme::WebDark,
        crate::ThemeId::HighContrast => crate::upstream::UpstreamTheme::TeamsHighContrast,
        crate::ThemeId::Light | crate::ThemeId::Classic => {
            crate::upstream::UpstreamTheme::TeamsLight
        }
        crate::ThemeId::Dark => crate::upstream::UpstreamTheme::TeamsDark,
    };
    crate::upstream::value(upstream_theme, token)
        .and_then(Color::parse_css)
        .unwrap_or(fallback)
}

impl Render for Badge {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // Badges are visual status descendants and deliberately never join the
        // keyboard focus order.
        self.render_badge()
    }
}

pub struct CounterBadge {
    value: Option<u32>,
    max: u32,
    dot: bool,
    show_zero: bool,
    theme: ResolvedTheme,
    color: BadgeColor,
}

impl CounterBadge {
    pub const KIND: crate::components::ComponentKind =
        crate::components::ComponentKind::CounterBadge;

    pub fn new(value: u32, theme: ResolvedTheme) -> Self {
        Self {
            value: Some(value),
            max: 99,
            dot: false,
            show_zero: false,
            theme,
            color: BadgeColor::Danger,
        }
    }

    pub fn dot(mut self, dot: bool) -> Self {
        self.dot = dot;
        self
    }

    pub fn max(mut self, max: u32) -> Self {
        self.max = max.max(1);
        self
    }

    pub fn show_zero(mut self, show_zero: bool) -> Self {
        self.show_zero = show_zero;
        self
    }

    pub fn color(mut self, color: BadgeColor) -> Self {
        self.color = color;
        self
    }
}

impl Render for CounterBadge {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if self.value == Some(0) && !self.show_zero && !self.dot {
            return div().size(px(0.0)).into_any_element();
        }
        let label = if self.dot {
            String::new()
        } else {
            self.value.map_or_else(String::new, |value| {
                if value > self.max {
                    format!("{}+", self.max)
                } else {
                    value.to_string()
                }
            })
        };
        let mut badge = Badge::new(label, self.theme)
            .shape(BadgeShape::Circular)
            .color(self.color)
            .size(BadgeSize::Small);
        if self.dot {
            badge = badge.size(BadgeSize::Tiny);
        }
        badge.render_badge()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresenceStatus {
    Available,
    Busy,
    DoNotDisturb,
    Away,
    Offline,
    OutOfOffice,
    Blocked,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresenceBadgeSize {
    Tiny,
    ExtraSmall,
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
    Custom(u32),
}

impl From<f32> for PresenceBadgeSize {
    fn from(value: f32) -> Self {
        Self::Custom(value.max(6.0) as u32)
    }
}

impl PresenceBadgeSize {
    fn pixels(self) -> f32 {
        match self {
            Self::Tiny => 6.0,
            Self::ExtraSmall => 10.0,
            Self::Small => 12.0,
            Self::Medium => 16.0,
            Self::Large => 20.0,
            Self::ExtraLarge => 28.0,
            Self::Custom(value) => value.max(6) as f32,
        }
    }

    fn icon_pixels(self) -> f32 {
        match self {
            Self::ExtraLarge => 20.0,
            _ => self.pixels(),
        }
    }
}

pub struct PresenceBadge {
    status: PresenceStatus,
    out_of_office: bool,
    size: PresenceBadgeSize,
    theme: ResolvedTheme,
    label: Option<SharedString>,
}

impl PresenceBadge {
    pub const KIND: crate::components::ComponentKind =
        crate::components::ComponentKind::PresenceBadge;

    pub fn new(status: PresenceStatus, theme: ResolvedTheme) -> Self {
        Self {
            status,
            out_of_office: false,
            size: PresenceBadgeSize::Medium,
            theme,
            label: None,
        }
    }

    pub fn out_of_office(mut self, value: bool) -> Self {
        self.out_of_office = value;
        self
    }

    pub fn size(mut self, size: impl Into<PresenceBadgeSize>) -> Self {
        self.size = size.into();
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl Render for PresenceBadge {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let busy = matches!(
            self.status,
            PresenceStatus::Busy | PresenceStatus::DoNotDisturb | PresenceStatus::Blocked
        );
        let color = if self.out_of_office
            && matches!(
                self.status,
                PresenceStatus::Away | PresenceStatus::Offline | PresenceStatus::OutOfOffice
            ) {
            token_color(
                self.theme,
                "colorPaletteBerryForeground3",
                colors.foreground2,
            )
        } else if self.status == PresenceStatus::Available {
            token_color(
                self.theme,
                "colorPaletteLightGreenForeground3",
                self.theme.product.presence_online,
            )
        } else if busy {
            token_color(
                self.theme,
                "colorPaletteRedBackground3",
                self.theme.product.presence_busy,
            )
        } else {
            match self.status {
                PresenceStatus::Away => token_color(
                    self.theme,
                    "colorPaletteMarigoldBackground3",
                    self.theme.product.presence_away,
                ),
                PresenceStatus::OutOfOffice => token_color(
                    self.theme,
                    "colorPaletteBerryForeground3",
                    colors.foreground2,
                ),
                PresenceStatus::Offline | PresenceStatus::Unknown => {
                    token_color(self.theme, "colorNeutralForeground3", colors.foreground3)
                }
                PresenceStatus::Available
                | PresenceStatus::Busy
                | PresenceStatus::DoNotDisturb
                | PresenceStatus::Blocked => unreachable!(),
            }
        };
        let status_text = match self.status {
            PresenceStatus::Available => "available",
            PresenceStatus::Busy => "busy",
            PresenceStatus::DoNotDisturb => "do not disturb",
            PresenceStatus::Away => "away",
            PresenceStatus::Offline => "offline",
            PresenceStatus::OutOfOffice => "out of office",
            PresenceStatus::Blocked => "blocked",
            PresenceStatus::Unknown => "unknown",
        };
        let label = self.label.clone().unwrap_or_else(|| {
            let mut accessible = status_text.to_owned();
            if self.out_of_office && self.status != PresenceStatus::OutOfOffice {
                accessible.push_str(" out of office");
            }
            SharedString::from(accessible)
        });
        let icon: &[u8] = match (self.status, self.out_of_office) {
            (PresenceStatus::Available, false) => PRESENCE_AVAILABLE_FILLED,
            (PresenceStatus::Available, true) => PRESENCE_AVAILABLE_REGULAR,
            (PresenceStatus::Away, false) => PRESENCE_AWAY_FILLED,
            (PresenceStatus::Away, true) | (PresenceStatus::Offline, true) => PRESENCE_OOF,
            (PresenceStatus::Busy, false) => PRESENCE_BUSY_FILLED,
            (PresenceStatus::Busy, true) | (PresenceStatus::Unknown, _) => PRESENCE_UNKNOWN,
            (PresenceStatus::DoNotDisturb, false) => PRESENCE_DND_FILLED,
            (PresenceStatus::DoNotDisturb, true) => PRESENCE_DND_REGULAR,
            (PresenceStatus::Offline, false) => PRESENCE_OFFLINE,
            (PresenceStatus::Blocked, _) => PRESENCE_BLOCKED,
            (PresenceStatus::OutOfOffice, _) => PRESENCE_OOF,
        };
        let icon_size = px(self.size.icon_pixels());
        div()
            .id("fluent-presence-badge")
            .size(px(self.size.pixels()))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(token_color(self.theme, "colorNeutralBackground1", colors.background1).to_gpui())
            .text_color(color.to_gpui())
            .role(gpui::Role::Image)
            .aria_label(label)
            .child(svg().size(icon_size).data(icon).text_color(color.to_gpui()))
    }
}

const PRESENCE_AVAILABLE_FILLED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="currentColor"/><path d="m4.4 8.1 2.2 2.2 5-5" fill="none" stroke="white" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
const PRESENCE_AVAILABLE_REGULAR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="m4.7 8.1 2 2 4.6-4.6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
const PRESENCE_BUSY_FILLED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="currentColor"/><path d="M4.5 8h7" stroke="white" stroke-width="1.7" stroke-linecap="round"/></svg>"#;
const PRESENCE_AWAY_FILLED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="currentColor"/><path d="M8 4.2v4l2.6 1.5" fill="none" stroke="white" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
const PRESENCE_DND_FILLED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="currentColor"/><path d="M4.3 8h7.4" stroke="white" stroke-width="2.2" stroke-linecap="round"/></svg>"#;
const PRESENCE_DND_REGULAR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M4.5 8h7" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/></svg>"#;
const PRESENCE_OFFLINE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.3" fill="none" stroke="currentColor" stroke-width="1.5"/></svg>"#;
const PRESENCE_BLOCKED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.4" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="m3.5 12.5 9-9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>"#;
const PRESENCE_UNKNOWN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.3" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M6.2 6.1a1.9 1.9 0 1 1 3.2 1.4c-.9.8-1.4 1.2-1.4 2.3M8 12.1v.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>"#;
const PRESENCE_OOF: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.4" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M5 10.5 10.6 5m0 0H7.5m3.1 0v3.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;

pub struct Label {
    text: SharedString,
    required: Option<SharedString>,
    disabled: bool,
    theme: ResolvedTheme,
}

impl Label {
    pub const KIND: crate::components::ComponentKind = crate::components::ComponentKind::Label;

    pub fn new(text: impl Into<SharedString>, theme: ResolvedTheme) -> Self {
        Self {
            text: text.into(),
            required: None,
            disabled: false,
            theme,
        }
    }

    pub fn required(mut self, marker: impl Into<SharedString>) -> Self {
        self.required = Some(marker.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Render for Label {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let foreground = if self.disabled {
            self.theme.colors.foreground_disabled
        } else {
            self.theme.colors.foreground1
        };
        let mut label = div()
            .id("fluent-label")
            .flex()
            .items_center()
            .gap(px(Spacing::XXS))
            .role(gpui::Role::Label)
            .text_color(foreground.to_gpui())
            .text_size(px(TextRole::Body.metrics().size))
            .child(self.text.clone());
        if let Some(marker) = &self.required {
            label = label.child(
                div()
                    .text_color(self.theme.colors.danger_foreground.to_gpui())
                    .child(marker.clone()),
            );
        }
        label
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextWeight {
    #[default]
    Regular,
    Medium,
    Semibold,
    Bold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextFont {
    #[default]
    Base,
    Monospace,
    Numeric,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextPreset {
    Body1,
    Body1Strong,
    Body1Stronger,
    Body2,
    Caption1,
    Caption1Strong,
    Caption1Stronger,
    Caption2,
    Caption2Strong,
    Display,
    LargeTitle,
    Subtitle1,
    Subtitle2,
    Subtitle2Stronger,
    Title1,
    Title2,
    Title3,
}

impl TextPreset {
    const fn metrics(self) -> (u16, f32, TextWeight) {
        use TextWeight::{Bold, Regular, Semibold};

        match self {
            Self::Body1 => (300, 20.0, Regular),
            Self::Body1Strong => (300, 20.0, Semibold),
            Self::Body1Stronger => (300, 20.0, Bold),
            Self::Body2 => (400, 22.0, Regular),
            Self::Caption1 => (200, 16.0, Regular),
            Self::Caption1Strong => (200, 16.0, Semibold),
            Self::Caption1Stronger => (200, 16.0, Bold),
            Self::Caption2 => (100, 14.0, Regular),
            Self::Caption2Strong => (100, 14.0, Semibold),
            Self::Display => (1000, 92.0, Semibold),
            Self::LargeTitle => (900, 52.0, Semibold),
            Self::Subtitle1 => (500, 28.0, Semibold),
            Self::Subtitle2 => (400, 22.0, Semibold),
            Self::Subtitle2Stronger => (400, 22.0, Bold),
            Self::Title1 => (800, 40.0, Semibold),
            Self::Title2 => (700, 36.0, Semibold),
            Self::Title3 => (600, 32.0, Semibold),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
    Justify,
}

pub struct Text {
    text: SharedString,
    size: u16,
    line_height: Option<f32>,
    weight: TextWeight,
    font: TextFont,
    align: TextAlign,
    color: Option<Color>,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    truncate: bool,
    line_clamp: Option<usize>,
    block: bool,
    wrap: bool,
    theme: ResolvedTheme,
}

impl Text {
    pub fn new(text: impl Into<SharedString>, theme: ResolvedTheme) -> Self {
        Self {
            text: text.into(),
            size: 300,
            line_height: None,
            weight: TextWeight::Regular,
            font: TextFont::Base,
            align: TextAlign::Start,
            color: None,
            italic: false,
            underline: false,
            strikethrough: false,
            truncate: false,
            line_clamp: None,
            block: false,
            wrap: true,
            theme,
        }
    }

    pub fn size(mut self, size: u16) -> Self {
        self.size = size.clamp(100, 1000);
        self.line_height = None;
        self
    }
    pub fn preset(mut self, preset: TextPreset) -> Self {
        let (size, line_height, weight) = preset.metrics();
        self.size = size;
        self.line_height = Some(line_height);
        self.weight = weight;
        self
    }
    pub fn weight(mut self, weight: TextWeight) -> Self {
        self.weight = weight;
        self
    }
    pub fn font(mut self, font: TextFont) -> Self {
        self.font = font;
        self
    }
    pub fn line_height(mut self, pixels: f32) -> Self {
        self.line_height = Some(pixels.max(0.0));
        self
    }
    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
    pub fn italic(mut self, value: bool) -> Self {
        self.italic = value;
        self
    }
    pub fn underline(mut self, value: bool) -> Self {
        self.underline = value;
        self
    }
    pub fn strikethrough(mut self, value: bool) -> Self {
        self.strikethrough = value;
        self
    }
    pub fn truncate(mut self, value: bool) -> Self {
        self.truncate = value;
        self
    }
    pub fn line_clamp(mut self, lines: usize) -> Self {
        self.line_clamp = Some(lines.max(1));
        self
    }
    pub fn block(mut self, value: bool) -> Self {
        self.block = value;
        self
    }
    pub fn wrap(mut self, value: bool) -> Self {
        self.wrap = value;
        self
    }
}

impl Render for Text {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (font_size, token_line_height) = match self.size {
            100 => (10.0, 14.0),
            200 => (12.0, 16.0),
            300 => (14.0, 20.0),
            400 => (16.0, 22.0),
            500 => (20.0, 28.0),
            600 => (24.0, 32.0),
            700 => (28.0, 36.0),
            800 => (32.0, 40.0),
            900 => (40.0, 52.0),
            _ => (68.0, 92.0),
        };
        let weight = match self.weight {
            TextWeight::Regular => gpui::FontWeight::NORMAL,
            TextWeight::Medium => gpui::FontWeight::MEDIUM,
            TextWeight::Semibold => gpui::FontWeight::SEMIBOLD,
            TextWeight::Bold => gpui::FontWeight::BOLD,
        };
        let font_family = match self.font {
            TextFont::Base => crate::foundations::font_family(),
            TextFont::Monospace if cfg!(target_os = "windows") => "Consolas",
            TextFont::Monospace => "monospace",
            TextFont::Numeric if cfg!(target_os = "windows") => "Bahnschrift",
            TextFont::Numeric => crate::foundations::font_family(),
        };
        let mut text = div()
            .text_size(px(font_size))
            .line_height(px(self.line_height.unwrap_or(token_line_height)))
            .font_weight(weight)
            .font_family(font_family)
            .text_color(
                self.color
                    .unwrap_or(self.theme.colors.foreground1)
                    .to_gpui(),
            );
        text = if self.wrap {
            text.whitespace_normal()
        } else {
            text.whitespace_nowrap()
        };
        text = match self.align {
            TextAlign::Start => text.text_left(),
            TextAlign::Center => text.text_center(),
            TextAlign::End => text.text_right(),
            TextAlign::Justify => text.text_left(),
        };
        if self.italic {
            text = text.italic();
        }
        if self.underline {
            text = text.underline();
        }
        if self.strikethrough {
            text = text.line_through();
        }
        if self.truncate {
            text = text.truncate();
        }
        if let Some(lines) = self.line_clamp {
            text = text.line_clamp(lines);
        }
        if self.block {
            text = text.w_full();
        }
        text.child(self.text.clone())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DividerAppearance {
    #[default]
    Default,
    Brand,
    Strong,
    Subtle,
}

pub struct Divider {
    content: Option<SharedString>,
    vertical: bool,
    inset: bool,
    appearance: DividerAppearance,
    theme: ResolvedTheme,
}

impl Divider {
    pub const KIND: crate::components::ComponentKind = crate::components::ComponentKind::Divider;

    pub fn new(theme: ResolvedTheme) -> Self {
        Self {
            content: None,
            vertical: false,
            inset: false,
            appearance: DividerAppearance::Default,
            theme,
        }
    }
    pub fn content(mut self, content: impl Into<SharedString>) -> Self {
        self.content = Some(content.into());
        self
    }
    pub fn vertical(mut self, vertical: bool) -> Self {
        self.vertical = vertical;
        self
    }
    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }
    pub fn appearance(mut self, appearance: DividerAppearance) -> Self {
        self.appearance = appearance;
        self
    }
}

impl Render for Divider {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let color = match self.appearance {
            DividerAppearance::Default => self.theme.colors.stroke2,
            DividerAppearance::Brand => self.theme.colors.brand_background,
            DividerAppearance::Strong => self.theme.colors.stroke1,
            DividerAppearance::Subtle => self.theme.colors.background3,
        }
        .to_gpui();
        let inset = if self.inset {
            Spacing::LARGE
        } else {
            Spacing::NONE
        };
        let mut root = div().id("fluent-divider").flex().items_center();
        if self.vertical {
            root = root
                .flex_col()
                .self_stretch()
                .px(px(0.0))
                .py(px(inset))
                .min_w(px(1.0));
        } else {
            root = root.w_full().px(px(inset)).min_h(px(1.0));
        }
        if let Some(content) = &self.content {
            if self.vertical {
                root = root
                    .child(div().w_full().h(px(1.0)).bg(color))
                    .child(
                        div()
                            .px(px(Spacing::SMALL))
                            .py(px(Spacing::XS))
                            .child(content.clone()),
                    )
                    .child(div().w_full().h(px(1.0)).bg(color));
            } else {
                root = root
                    .child(div().h(px(1.0)).flex_1().bg(color))
                    .child(div().px(px(Spacing::SMALL)).child(content.clone()))
                    .child(div().h(px(1.0)).flex_1().bg(color));
            }
        } else if self.vertical {
            root = root.w(px(1.0)).bg(color);
        } else {
            root = root.h(px(1.0)).bg(color);
        }
        root
    }
}

pub struct Image {
    source: SharedString,
    alt: SharedString,
    width: f32,
    height: f32,
    fit: ImageFit,
    shape: ImageShape,
    bordered: bool,
    shadow: bool,
    block: bool,
    fallback: Option<SharedString>,
    loading: Option<SharedString>,
    theme: ResolvedTheme,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFit {
    Fill,
    Center,
    Contain,
    #[default]
    Default,
    Cover,
    ScaleDown,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageShape {
    #[default]
    Square,
    Circular,
    Rounded,
}

impl Image {
    pub const KIND: crate::components::ComponentKind = crate::components::ComponentKind::Image;

    pub fn new(
        source: impl Into<SharedString>,
        alt: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            source: source.into(),
            alt: alt.into(),
            width: 160.0,
            height: 100.0,
            fit: ImageFit::Default,
            shape: ImageShape::Square,
            bordered: false,
            shadow: false,
            block: false,
            fallback: None,
            loading: None,
            theme,
        }
    }
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width.max(1.0);
        self.height = height.max(1.0);
        self
    }
    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }
    pub fn shape(mut self, shape: ImageShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }
    pub fn shadow(mut self, shadow: bool) -> Self {
        self.shadow = shadow;
        self
    }
    pub fn block(mut self, block: bool) -> Self {
        self.block = block;
        self
    }
    pub fn fallback(mut self, content: impl Into<SharedString>) -> Self {
        self.fallback = Some(content.into());
        self
    }
    pub fn loading(mut self, content: impl Into<SharedString>) -> Self {
        self.loading = Some(content.into());
        self
    }
}

impl Render for Image {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let width = self.width;
        let height = self.height;
        let fit = match self.fit {
            ImageFit::Fill => gpui::ObjectFit::Fill,
            ImageFit::Center => gpui::ObjectFit::None,
            ImageFit::Contain => gpui::ObjectFit::Contain,
            ImageFit::Default => gpui::ObjectFit::Fill,
            ImageFit::Cover => gpui::ObjectFit::Cover,
            ImageFit::ScaleDown => gpui::ObjectFit::ScaleDown,
            ImageFit::None => gpui::ObjectFit::None,
        };
        let mut image = img(self.source.clone()).h(px(height)).object_fit(fit);
        image = if self.block {
            image.w_full()
        } else {
            image.w(px(width))
        };
        if let Some(fallback) = self.fallback.clone() {
            image = image.with_fallback(move || {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(width.min(height)))
                    .bg(theme.colors.background3.to_gpui())
                    .text_color(theme.colors.foreground2.to_gpui())
                    .child(fallback.clone())
                    .into_any_element()
            });
        }
        if let Some(loading) = self.loading.clone() {
            image = image.with_loading(move || {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(width.min(height)))
                    .bg(theme.colors.background2.to_gpui())
                    .text_color(theme.colors.foreground2.to_gpui())
                    .child(loading.clone())
                    .into_any_element()
            });
        }
        let mut root = div()
            .id("fluent-image")
            .w(px(width))
            .h(px(height))
            .role(gpui::Role::Image)
            .aria_label(self.alt.clone())
            .overflow_hidden()
            .child(image);
        root = match self.shape {
            ImageShape::Square => root.rounded_none(),
            ImageShape::Circular => root.rounded_full(),
            ImageShape::Rounded => root.rounded_md(),
        };
        if self.block {
            root = root.w_full();
        }
        if self.bordered {
            root = root.border_1().border_color(
                token_color(theme, "colorNeutralStroke1", theme.colors.stroke2).to_gpui(),
            );
        }
        if self.shadow {
            root = root.shadow(crate::foundations::Elevation::Level4.gpui_shadows(&theme));
        }
        root
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressBarShape {
    #[default]
    Rounded,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressBarColor {
    #[default]
    Brand,
    Success,
    Warning,
    Error,
}

impl From<BadgeColor> for ProgressBarColor {
    fn from(value: BadgeColor) -> Self {
        match value {
            BadgeColor::Success => Self::Success,
            BadgeColor::Warning => Self::Warning,
            BadgeColor::Danger | BadgeColor::Severe => Self::Error,
            _ => Self::Brand,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ProgressBarThickness {
    #[default]
    Medium,
    Large,
    Custom(f32),
}

impl From<f32> for ProgressBarThickness {
    fn from(value: f32) -> Self {
        Self::Custom(value)
    }
}

impl ProgressBarThickness {
    fn pixels(self) -> f32 {
        match self {
            Self::Medium => 2.0,
            Self::Large => 4.0,
            Self::Custom(value) => value.max(1.0),
        }
    }
}

pub struct ProgressBar {
    value: Option<f32>,
    max: f32,
    thickness: ProgressBarThickness,
    shape: ProgressBarShape,
    color: ProgressBarColor,
    color_explicit: bool,
    indeterminate_motion: bool,
    label: Option<SharedString>,
    field_description: Option<SharedString>,
    accessibility_id: Option<SharedString>,
    reduced_motion_pulse_started: Option<std::time::Instant>,
    reduced_motion_pulse_opacity: f32,
    reduced_motion_pulse_generation: u64,
    reduced_motion_pulse_task: Task<()>,
    reduced_motion_pulse_running: bool,
    theme: ResolvedTheme,
}

impl ProgressBar {
    pub const KIND: crate::components::ComponentKind =
        crate::components::ComponentKind::ProgressBar;

    pub fn new(theme: ResolvedTheme) -> Self {
        Self {
            value: None,
            max: 1.0,
            thickness: ProgressBarThickness::Medium,
            shape: ProgressBarShape::Rounded,
            color: ProgressBarColor::Brand,
            color_explicit: false,
            indeterminate_motion: true,
            label: None,
            field_description: None,
            accessibility_id: None,
            reduced_motion_pulse_started: None,
            reduced_motion_pulse_opacity: 0.2,
            reduced_motion_pulse_generation: 0,
            reduced_motion_pulse_task: Task::ready(()),
            reduced_motion_pulse_running: false,
            theme,
        }
    }
    pub fn value(mut self, value: f32) -> Self {
        self.value = Some(value);
        self
    }
    pub fn indeterminate(mut self) -> Self {
        self.value = None;
        self
    }
    pub fn max(mut self, max: f32) -> Self {
        self.max = if max <= 0.0 { 1.0 } else { max };
        if let Some(value) = self.value {
            self.value = Some(value.min(self.max));
        }
        self
    }
    pub fn thickness(mut self, thickness: impl Into<ProgressBarThickness>) -> Self {
        self.thickness = thickness.into();
        self
    }
    pub fn shape(mut self, shape: ProgressBarShape) -> Self {
        self.shape = shape;
        self
    }
    pub fn color(mut self, color: ProgressBarColor) -> Self {
        self.color = color;
        self.color_explicit = true;
        self
    }
    pub fn indeterminate_motion(mut self, enabled: bool) -> Self {
        self.indeterminate_motion = enabled;
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.field_description = Some(description.into());
        self
    }
    pub fn validation(mut self, color: BadgeColor) -> Self {
        self.color = color.into();
        self.color_explicit = true;
        self
    }

    /// Update a mounted progress value. Pass None for an indeterminate bar.
    pub fn set_value(&mut self, value: Option<f32>, cx: &mut Context<Self>) {
        self.value = value.map(|value| clamp_progress_value(value, self.max));
        if self.value.is_some() {
            self.stop_reduced_motion_pulse();
        }
        cx.notify();
    }

    pub fn set_max(&mut self, max: f32, cx: &mut Context<Self>) {
        self.max = if max <= 0.0 { 1.0 } else { max };
        if let Some(value) = self.value {
            self.value = Some(clamp_progress_value(value, self.max));
        }
        cx.notify();
    }

    pub fn set_color(&mut self, color: ProgressBarColor, cx: &mut Context<Self>) {
        self.color = color;
        self.color_explicit = true;
        cx.notify();
    }

    fn pulse_opacity_at(&self, now: std::time::Instant) -> f32 {
        let Some(started) = self.reduced_motion_pulse_started else {
            return 0.2;
        };
        let phase = (now.duration_since(started).as_secs_f32() % 3.0) / 3.0;
        if phase <= 0.5 {
            0.2 + phase * 1.6
        } else {
            1.8 - phase * 1.6
        }
    }

    fn schedule_reduced_motion_pulse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reduced_motion_pulse_running {
            return;
        }
        self.reduced_motion_pulse_running = true;
        let generation = self.reduced_motion_pulse_generation;
        let entity = cx.weak_entity();
        self.reduced_motion_pulse_task = window.spawn(cx, async move |async_cx| {
            loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
                let update = async_cx.update(|_window, app| {
                    entity.update(app, |this, cx| {
                        if this.reduced_motion_pulse_generation != generation
                            || this.value.is_some()
                            || !cx.reduce_motion()
                        {
                            this.reduced_motion_pulse_running = false;
                            return false;
                        }
                        this.reduced_motion_pulse_opacity =
                            this.pulse_opacity_at(std::time::Instant::now());
                        cx.notify();
                        true
                    })
                });
                if !matches!(update, Ok(Ok(true))) {
                    break;
                }
            }
        });
    }

    fn stop_reduced_motion_pulse(&mut self) {
        self.reduced_motion_pulse_generation = self.reduced_motion_pulse_generation.wrapping_add(1);
        self.reduced_motion_pulse_task = Task::ready(());
        self.reduced_motion_pulse_running = false;
        self.reduced_motion_pulse_started = None;
        self.reduced_motion_pulse_opacity = 0.2;
    }
}

impl FieldControl for ProgressBar {
    fn apply_field_context(mut self, field: FieldControlContext) -> Self {
        if self.label.is_none() {
            self.label = field.label;
        }
        self.field_description = field.description;
        self.accessibility_id = Some(field.control_id);
        if !self.color_explicit {
            self.color = match field.validation_state {
                FieldValidationState::Error => ProgressBarColor::Error,
                FieldValidationState::Warning => ProgressBarColor::Warning,
                FieldValidationState::Success => ProgressBarColor::Success,
                FieldValidationState::None => ProgressBarColor::Brand,
            };
        }
        self
    }
}

impl Render for ProgressBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self
            .value
            .map(|value| clamp_progress_value(value, self.max));
        let reduced_motion = cx.reduce_motion();
        if value.is_none() && reduced_motion && self.indeterminate_motion {
            if self.reduced_motion_pulse_started.is_none() {
                self.reduced_motion_pulse_started = Some(std::time::Instant::now());
                self.reduced_motion_pulse_opacity = 0.2;
            }
            self.schedule_reduced_motion_pulse(window, cx);
        } else if self.reduced_motion_pulse_started.is_some() || self.reduced_motion_pulse_running {
            self.stop_reduced_motion_pulse();
        }
        let progress_color = match self.color {
            ProgressBarColor::Error => token_color(
                self.theme,
                "colorPaletteRedBackground3",
                self.theme.colors.danger_foreground,
            ),
            ProgressBarColor::Success => token_color(
                self.theme,
                "colorPaletteGreenBackground3",
                self.theme.colors.success_foreground,
            ),
            ProgressBarColor::Warning => token_color(
                self.theme,
                "colorPaletteDarkOrangeBackground3",
                self.theme.colors.warning_foreground,
            ),
            ProgressBarColor::Brand => token_color(
                self.theme,
                "colorCompoundBrandBackground",
                self.theme.colors.brand_background,
            ),
        };
        let track = token_color(
            self.theme,
            "colorNeutralBackground6",
            self.theme.colors.background3,
        );
        let mut bar = div()
            .id("fluent-progressbar-track")
            .w_full()
            .h(px(self.thickness.pixels()))
            .overflow_hidden()
            .bg(track.to_gpui())
            .role(gpui::Role::ProgressIndicator)
            .when(self.shape == ProgressBarShape::Rounded, |bar| {
                bar.rounded_full()
            })
            .when(self.shape == ProgressBarShape::Square, |bar| {
                bar.rounded_none()
            });
        if let Some(label) = self.label.clone() {
            bar = bar.aria_label(label);
        }
        if let Some(description) = self.field_description.clone() {
            bar = bar.aria_description(description);
        }
        if let Some(accessibility_id) = self.accessibility_id.clone() {
            bar = bar.accessibility_id(accessibility_id);
        }
        let fill = if let Some(value) = value {
            let fraction = (value / self.max).clamp(0.0, 1.0);
            bar = bar
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(self.max as f64)
                .aria_numeric_value(value as f64);
            let fill = div()
                .h_full()
                .w(relative(fraction))
                .bg(progress_color.to_gpui());
            let fill = match self.shape {
                ProgressBarShape::Rounded => fill.rounded_full(),
                ProgressBarShape::Square => fill.rounded_none(),
            };
            fill.into_any_element()
        } else if reduced_motion && self.indeterminate_motion {
            indeterminate_progress_fill(1.0, progress_color, track, self.shape)
                .opacity(self.reduced_motion_pulse_opacity)
                .into_any_element()
        } else {
            let fill =
                indeterminate_progress_fill(0.32, progress_color, track, self.shape).absolute();
            if self.indeterminate_motion {
                fill.with_animation(
                    "fluent-progress-indeterminate",
                    Animation::new(Duration::from_millis(3000)).repeat(),
                    |bar, progress| bar.left(relative(-0.32 + progress * 1.32)),
                )
                .into_any_element()
            } else {
                fill.into_any_element()
            }
        };
        bar.child(div().relative().size_full().child(fill))
    }
}

fn clamp_progress_value(value: f32, max: f32) -> f32 {
    if value < 0.0 {
        0.0
    } else if value > max {
        max
    } else {
        value
    }
}

fn indeterminate_progress_fill(
    width: f32,
    color: Color,
    track: Color,
    shape: ProgressBarShape,
) -> gpui::Div {
    let transparent = Color::TRANSPARENT.to_gpui();
    let left_gradient = div().h_full().w(relative(0.5)).bg(linear_gradient(
        90.0,
        linear_color_stop(track.to_gpui(), 0.0),
        linear_color_stop(transparent, 1.0),
    ));
    let right_gradient = div().h_full().w(relative(0.5)).bg(linear_gradient(
        90.0,
        linear_color_stop(transparent, 0.0),
        linear_color_stop(track.to_gpui(), 1.0),
    ));
    let mut fill = div()
        .h_full()
        .w(relative(width))
        .flex()
        .overflow_hidden()
        .bg(color.to_gpui());
    fill = match shape {
        ProgressBarShape::Rounded => fill.rounded_full(),
        ProgressBarShape::Square => fill.rounded_none(),
    };
    fill.child(left_gradient).child(right_gradient)
}

const SPINNER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-dasharray="42 16"/></svg>"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpinnerSize {
    ExtraTiny,
    Tiny,
    ExtraSmall,
    Small,
    #[default]
    Medium,
    Large,
    ExtraLarge,
    Huge,
    Custom(u32),
}

impl From<f32> for SpinnerSize {
    fn from(value: f32) -> Self {
        Self::Custom(value.max(16.0) as u32)
    }
}

impl SpinnerSize {
    fn pixels(self) -> f32 {
        match self {
            Self::ExtraTiny => 16.0,
            Self::Tiny => 20.0,
            Self::ExtraSmall => 24.0,
            Self::Small => 28.0,
            Self::Medium => 32.0,
            Self::Large => 36.0,
            Self::ExtraLarge => 40.0,
            Self::Huge => 44.0,
            Self::Custom(value) => value.max(16) as f32,
        }
    }

    fn label_pixels(self) -> f32 {
        match self {
            Self::ExtraTiny | Self::Tiny | Self::ExtraSmall | Self::Small | Self::Custom(_) => 12.0,
            Self::Medium | Self::Large | Self::ExtraLarge => 16.0,
            Self::Huge => 20.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpinnerAppearance {
    #[default]
    Primary,
    Inverted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpinnerLabelPosition {
    Above,
    Below,
    Before,
    #[default]
    After,
}

pub struct Spinner {
    size: SpinnerSize,
    appearance: SpinnerAppearance,
    label_position: SpinnerLabelPosition,
    label: Option<SharedString>,
    delay: Duration,
    delay_started: bool,
    delay_elapsed: bool,
    delay_task: Task<()>,
    role: gpui::Role,
    theme: ResolvedTheme,
}

impl Spinner {
    pub const KIND: crate::components::ComponentKind = crate::components::ComponentKind::Spinner;

    pub fn new(theme: ResolvedTheme) -> Self {
        Self {
            size: SpinnerSize::Medium,
            appearance: SpinnerAppearance::Primary,
            label_position: SpinnerLabelPosition::After,
            label: None,
            delay: Duration::ZERO,
            delay_started: false,
            delay_elapsed: false,
            delay_task: Task::ready(()),
            role: gpui::Role::ProgressIndicator,
            theme,
        }
    }
    pub fn size(mut self, size: impl Into<SpinnerSize>) -> Self {
        self.size = size.into();
        self
    }
    pub fn appearance(mut self, appearance: SpinnerAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn label_position(mut self, position: SpinnerLabelPosition) -> Self {
        self.label_position = position;
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
    pub fn label_after(mut self, after: bool) -> Self {
        self.label_position = if after {
            SpinnerLabelPosition::After
        } else {
            SpinnerLabelPosition::Before
        };
        self
    }
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
    pub fn delay_ms(mut self, delay_ms: u64) -> Self {
        self.delay = Duration::from_millis(delay_ms);
        self
    }
    pub fn role(mut self, role: gpui::Role) -> Self {
        self.role = role;
        self
    }
}

impl Render for Spinner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let label = self.label.clone();
        if !self.delay.is_zero() && !self.delay_elapsed && !self.delay_started {
            self.delay_started = true;
            let delay = self.delay;
            let entity = cx.weak_entity();
            self.delay_task = window.spawn(cx, async move |async_cx| {
                async_cx.background_executor().timer(delay).await;
                let _ = async_cx.update(|_, app| {
                    entity.update(app, |this, cx| {
                        this.delay_elapsed = true;
                        cx.notify();
                    })
                });
            });
        }
        let reduced_motion = cx.reduce_motion();
        let spinner_color = if self.appearance == SpinnerAppearance::Inverted {
            token_color(
                self.theme,
                "colorNeutralStrokeOnBrand2",
                Color::rgb(0xFFFFFF),
            )
        } else {
            token_color(self.theme, "colorBrandStroke1", colors.brand_background)
        };
        let spinner = svg()
            .size(px(self.size.pixels()))
            .data(SPINNER_SVG)
            .text_color(spinner_color.to_gpui())
            .with_timed_transformation(TimedTransformation::rotation(
                if reduced_motion {
                    Duration::from_millis(1800)
                } else {
                    Duration::from_millis(1500)
                },
                Transformation::default(),
            ))
            .id("fluent-spinner");
        let mut root = div()
            .id("fluent-spinner-root")
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .role(self.role);
        if matches!(
            self.label_position,
            SpinnerLabelPosition::Above | SpinnerLabelPosition::Below
        ) {
            root = root.flex_col();
        }
        if !self.delay_elapsed && !self.delay.is_zero() {
            return root;
        }
        if let Some(label_name) = label.clone() {
            root = root.aria_label(label_name);
        }
        if let Some(label) = label {
            let label_color = if self.appearance == SpinnerAppearance::Inverted {
                token_color(
                    self.theme,
                    "colorNeutralForegroundStaticInverted",
                    Color::rgb(0xFFFFFF),
                )
            } else {
                colors.foreground1
            };
            let label_node = div()
                .text_size(px(self.size.label_pixels()))
                .text_color(label_color.to_gpui())
                .child(label);
            if matches!(
                self.label_position,
                SpinnerLabelPosition::Before | SpinnerLabelPosition::Above
            ) {
                root = root.child(label_node).child(spinner);
            } else {
                root = root.child(spinner).child(label_node);
            }
        } else {
            root = root.child(spinner);
        }
        root
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkeletonShape {
    #[default]
    Rectangle,
    Square,
    Circle,
    Text,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkeletonAnimation {
    #[default]
    Wave,
    Pulse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkeletonAppearance {
    #[default]
    Opaque,
    Translucent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkeletonItemSize {
    Eight,
    Twelve,
    Fourteen,
    #[default]
    Sixteen,
    Twenty,
    TwentyTwo,
    TwentyFour,
    TwentyEight,
    ThirtyTwo,
    ThirtySix,
    Forty,
    FortyEight,
    FiftyTwo,
    FiftySix,
    SixtyFour,
    SeventyTwo,
    NinetyTwo,
    NinetySix,
    OneHundredTwenty,
    OneHundredTwentyEight,
}

#[derive(Clone, Copy)]
pub(super) enum SkeletonItemWidth {
    Fill,
    Fixed(f32),
    Fraction(f32),
}

impl SkeletonItemSize {
    pub const fn pixels(self) -> u32 {
        match self {
            Self::Eight => 8,
            Self::Twelve => 12,
            Self::Fourteen => 14,
            Self::Sixteen => 16,
            Self::Twenty => 20,
            Self::TwentyTwo => 22,
            Self::TwentyFour => 24,
            Self::TwentyEight => 28,
            Self::ThirtyTwo => 32,
            Self::ThirtySix => 36,
            Self::Forty => 40,
            Self::FortyEight => 48,
            Self::FiftyTwo => 52,
            Self::FiftySix => 56,
            Self::SixtyFour => 64,
            Self::SeventyTwo => 72,
            Self::NinetyTwo => 92,
            Self::NinetySix => 96,
            Self::OneHundredTwenty => 120,
            Self::OneHundredTwentyEight => 128,
        }
    }
}

impl From<u32> for SkeletonItemSize {
    fn from(value: u32) -> Self {
        const SIZES: [SkeletonItemSize; 20] = [
            SkeletonItemSize::Eight,
            SkeletonItemSize::Twelve,
            SkeletonItemSize::Fourteen,
            SkeletonItemSize::Sixteen,
            SkeletonItemSize::Twenty,
            SkeletonItemSize::TwentyTwo,
            SkeletonItemSize::TwentyFour,
            SkeletonItemSize::TwentyEight,
            SkeletonItemSize::ThirtyTwo,
            SkeletonItemSize::ThirtySix,
            SkeletonItemSize::Forty,
            SkeletonItemSize::FortyEight,
            SkeletonItemSize::FiftyTwo,
            SkeletonItemSize::FiftySix,
            SkeletonItemSize::SixtyFour,
            SkeletonItemSize::SeventyTwo,
            SkeletonItemSize::NinetyTwo,
            SkeletonItemSize::NinetySix,
            SkeletonItemSize::OneHundredTwenty,
            SkeletonItemSize::OneHundredTwentyEight,
        ];
        SIZES
            .into_iter()
            .min_by_key(|size| size.pixels().abs_diff(value))
            .unwrap_or_default()
    }
}

pub struct Skeleton {
    shape: SkeletonShape,
    shape_configured: bool,
    animation: SkeletonAnimation,
    appearance: SkeletonAppearance,
    width: Option<f32>,
    height: f32,
    item_size: SkeletonItemSize,
    item_size_configured: bool,
    lines: usize,
    animate: bool,
    theme: ResolvedTheme,
}

impl Skeleton {
    pub const KIND: crate::components::ComponentKind = crate::components::ComponentKind::Skeleton;

    pub fn new(theme: ResolvedTheme) -> Self {
        Self {
            shape: SkeletonShape::Rectangle,
            shape_configured: false,
            animation: SkeletonAnimation::Wave,
            appearance: SkeletonAppearance::Opaque,
            width: None,
            height: 16.0,
            item_size: SkeletonItemSize::Sixteen,
            item_size_configured: false,
            lines: 1,
            animate: true,
            theme,
        }
    }
    pub fn shape(mut self, shape: SkeletonShape) -> Self {
        self.shape = shape;
        self.shape_configured = true;
        self
    }
    pub fn animation(mut self, animation: SkeletonAnimation) -> Self {
        self.animation = animation;
        self
    }
    pub fn appearance(mut self, appearance: SkeletonAppearance) -> Self {
        self.appearance = appearance;
        self
    }
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = Some(width.max(1.0));
        self.height = height.max(1.0);
        self.item_size = (height as u32).into();
        self.item_size_configured = true;
        self
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(1.0));
        self
    }
    pub fn item_size(mut self, size: impl Into<SkeletonItemSize>) -> Self {
        self.item_size = size.into();
        self.height = self.item_size.pixels() as f32;
        self.item_size_configured = true;
        self
    }
    /// Apply this group's animation, appearance, shape, and size defaults to an
    /// item before mounting it. Item-level builders take precedence.
    pub fn configure_item(
        &self,
        item: super::interaction_parts::SkeletonItem,
    ) -> super::interaction_parts::SkeletonItem {
        item.apply_skeleton_defaults(
            self.animation,
            self.appearance,
            self.shape_configured.then_some(self.shape),
            self.item_size_configured.then_some(self.item_size),
        )
    }
    pub fn lines(mut self, lines: usize) -> Self {
        self.lines = lines.max(1);
        self.shape = SkeletonShape::Text;
        self
    }
    pub fn animated(mut self, animate: bool) -> Self {
        self.animate = animate;
        self
    }
}

impl Render for Skeleton {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shape = self.shape;
        let width = self.width;
        let height = self.height;
        let reduced_motion = cx.reduce_motion();
        let mut root = div()
            .id("fluent-skeleton")
            .flex()
            .flex_col()
            .gap(px(Spacing::XS))
            .tab_stop(false)
            .role(gpui::Role::ProgressIndicator)
            .aria_label("Loading content");
        root = if let Some(width) = width {
            root.w(px(width))
        } else {
            root.w_full()
        };
        let mut bones = Vec::with_capacity(if shape == SkeletonShape::Text {
            self.lines
        } else {
            1
        });
        for line in 0..if shape == SkeletonShape::Text {
            self.lines
        } else {
            1
        } {
            let width = if shape == SkeletonShape::Text && line + 1 == self.lines {
                width.map_or(SkeletonItemWidth::Fraction(0.72), |width| {
                    SkeletonItemWidth::Fixed(width * 0.72)
                })
            } else {
                width.map_or(SkeletonItemWidth::Fill, SkeletonItemWidth::Fixed)
            };
            bones.push(skeleton_item_view(
                format!("fluent-skeleton-item-{line}"),
                width,
                height,
                shape,
                self.animation,
                self.appearance,
                self.animate,
                reduced_motion,
                self.theme,
            ));
        }
        root.children(bones)
    }
}

pub(super) fn skeleton_item_view(
    id: impl Into<ElementId>,
    width: SkeletonItemWidth,
    height: f32,
    shape: SkeletonShape,
    animation: SkeletonAnimation,
    appearance: SkeletonAppearance,
    animated: bool,
    reduced_motion: bool,
    theme: ResolvedTheme,
) -> gpui::AnyElement {
    let opaque_base = token_color(theme, "colorNeutralStencil1", theme.colors.background3);
    let translucent_base = token_color(
        theme,
        "colorNeutralStencil1Alpha",
        theme.colors.background3.with_alpha(0x33),
    );
    let opaque_wave = token_color(theme, "colorNeutralStencil2", theme.colors.background2);
    let translucent_wave = token_color(
        theme,
        "colorNeutralStencil1Alpha",
        theme.colors.background3.with_alpha(0x33),
    );
    let (base_color, wave_color) = if appearance == SkeletonAppearance::Translucent {
        (translucent_base, translucent_wave)
    } else {
        (opaque_base, opaque_wave)
    };
    let width = match (shape, width) {
        (SkeletonShape::Circle | SkeletonShape::Square, SkeletonItemWidth::Fixed(width)) => {
            SkeletonItemWidth::Fixed(width.min(height))
        }
        (SkeletonShape::Circle | SkeletonShape::Square, _) => SkeletonItemWidth::Fixed(height),
        (_, width) => width,
    };
    let mut item = div().id(id).relative().h(px(height)).overflow_hidden();
    item = match width {
        SkeletonItemWidth::Fill => item.w_full(),
        SkeletonItemWidth::Fixed(width) => item.w(px(width)),
        SkeletonItemWidth::Fraction(width) => item.w(relative(width)),
    };
    item = match shape {
        SkeletonShape::Circle => item.rounded_full(),
        SkeletonShape::Square => item.rounded_none(),
        SkeletonShape::Rectangle | SkeletonShape::Text => item.rounded(px(4.0)),
    };

    if !animated || reduced_motion {
        return item.bg(base_color.to_gpui()).into_any_element();
    }

    match animation {
        SkeletonAnimation::Pulse => {
            let pulse_color = if appearance == SkeletonAppearance::Translucent {
                translucent_base
            } else {
                opaque_base
            };
            item.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(pulse_color.to_gpui())
                    .with_animation(
                        "fluent-skeleton-pulse",
                        Animation::new(Duration::from_millis(1000))
                            .repeat()
                            .with_easing(gpui::ease_in_out),
                        |overlay, progress| {
                            let triangular = if progress <= 0.5 {
                                1.0 - progress * 1.2
                            } else {
                                0.4 + (progress - 0.5) * 1.2
                            };
                            overlay.opacity(triangular)
                        },
                    ),
            )
            .into_any_element()
        }
        SkeletonAnimation::Wave => {
            let wave = div()
                .absolute()
                .inset_0()
                .flex()
                .child(div().h_full().w(relative(0.333)).bg(linear_gradient(
                    90.0,
                    linear_color_stop(base_color.to_gpui(), 0.0),
                    linear_color_stop(wave_color.to_gpui(), 1.0),
                )))
                .child(div().h_full().w(relative(0.334)).bg(wave_color.to_gpui()))
                .child(div().h_full().w(relative(0.333)).bg(linear_gradient(
                    90.0,
                    linear_color_stop(wave_color.to_gpui(), 0.0),
                    linear_color_stop(base_color.to_gpui(), 1.0),
                )))
                .with_animation(
                    "fluent-skeleton-wave",
                    Animation::new(Duration::from_millis(3000))
                        .repeat()
                        .with_easing(gpui::ease_in_out),
                    |overlay, progress| overlay.left(relative(-1.0 + progress * 2.0)),
                );
            item.bg(base_color.to_gpui()).child(wave).into_any_element()
        }
    }
}
