//! Selectable option row for Fluent Combobox and Dropdown listboxes.

use gpui::prelude::*;
use gpui::{App, ClickEvent, ElementId, SharedString, Window, div, px};

use crate::{ResolvedTheme, foundations::Spacing};

/// One option in a Combobox or Dropdown popup.
pub struct Option {
    id: ElementId,
    value: String,
    label: SharedString,
    secondary_text: std::option::Option<SharedString>,
    selected: bool,
    disabled: bool,
    theme: ResolvedTheme,
    on_select: std::option::Option<Box<dyn Fn(&str, &mut Window, &mut App) + 'static>>,
}

impl Option {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<String>,
        label: impl Into<SharedString>,
        theme: ResolvedTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            label: label.into(),
            secondary_text: None,
            selected: false,
            disabled: false,
            theme,
            on_select: None,
        }
    }

    pub fn secondary_text(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary_text = Some(text.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_select(mut self, listener: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(listener));
        self
    }

    pub fn render(self) -> gpui::Stateful<gpui::Div> {
        let mut row = div()
            .id(self.id)
            .role(gpui::Role::ListBoxOption)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .focusable()
            .tab_stop(false)
            .flex()
            .items_center()
            .gap(px(Spacing::SMALL))
            .w_full()
            .min_h(px(36.0))
            .px(px(Spacing::SMALL))
            .rounded_sm()
            .bg(if self.selected {
                self.theme.colors.background2.to_gpui()
            } else {
                self.theme.colors.background1.to_gpui()
            })
            .text_color(if self.disabled {
                self.theme.colors.foreground_disabled.to_gpui()
            } else {
                self.theme.colors.foreground1.to_gpui()
            });
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .child(self.label);
        if let Some(secondary) = self.secondary_text {
            content = content.child(
                div()
                    .text_size(px(12.0))
                    .text_color(self.theme.colors.foreground2.to_gpui())
                    .child(secondary),
            );
        }
        row = row.child(content);
        if self.selected {
            row = row.child(
                div()
                    .text_color(self.theme.colors.brand_foreground.to_gpui())
                    .child("✓"),
            );
        }
        if !self.disabled {
            row = row.hover(|style| style.bg(self.theme.colors.background2_hover.to_gpui()));
            if let Some(on_select) = self.on_select {
                let value = self.value;
                row = row.on_click(move |_: &ClickEvent, window, cx| on_select(&value, window, cx));
            }
        }
        row
    }
}
