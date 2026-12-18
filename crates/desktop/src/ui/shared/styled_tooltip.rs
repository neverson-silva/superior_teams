use std::time::Duration;

use gpui::{Animation, AnimationExt, Context, Render, SharedString, Window, div, prelude::*, px};

use crate::ui::theme::Theme;

/// The shared tooltip surface used by small icon buttons and navigation items.
/// GPUI owns hover timing and placement through `InteractiveElement::tooltip`;
/// this view carries the QML tooltip's timeout, theme, padding, width and typography.
pub struct StyledToolTip {
    pub theme: Theme,
    pub text: SharedString,
    pub max_width: f32,
}

impl StyledToolTip {
    pub fn new(theme: Theme, text: impl Into<SharedString>) -> Self {
        Self {
            theme,
            text: text.into(),
            max_width: 360.0,
        }
    }

    pub fn with_max_width(mut self, width: f32) -> Self {
        self.max_width = width.max(72.0);
        self
    }
}

impl Render for StyledToolTip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let _profile =
            crate::dev_profiling::profile_scope("ui.shared.styled_tooltip.StyledToolTip");
        div()
            .min_w(px(72.))
            .max_w(px(self.max_width))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(4.))
            .border_1()
            .border_color(self.theme.color("chatTooltipBorder"))
            .bg(self.theme.color("chatTooltipBackground"))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .text_size(px(12.))
            .text_color(self.theme.color("chatTooltipText"))
            .whitespace_normal()
            .line_clamp(3)
            .child(self.text.clone())
            .with_animation(
                "styled-tooltip-timeout",
                Animation::new(Duration::from_millis(4000)),
                |element, delta| element.opacity(if delta < 1.0 { 1.0 } else { 0.0 }),
            )
    }
}
