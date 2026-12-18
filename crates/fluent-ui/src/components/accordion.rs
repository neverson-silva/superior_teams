//! Native GPUI accordion with independent/collapsible panel state and
//! optional ARIA-style arrow navigation.

use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, KeyDownEvent, Render, SharedString, Window, div, px};

use crate::{ResolvedTheme, foundations::Spacing};

use super::{
    ComponentKind,
    behavior::{AccordionNavigation, BehaviorAction, DisclosureModel, InteractionKey},
};

type ToggleListener = dyn FnMut(&[String], &mut Window, &mut App) + 'static;

pub struct AccordionItem {
    pub value: String,
    pub heading: SharedString,
    pub content: SharedString,
    pub disabled: bool,
}

impl AccordionItem {
    pub fn new(
        value: impl Into<String>,
        heading: impl Into<SharedString>,
        content: impl Into<SharedString>,
    ) -> Self {
        Self {
            value: value.into(),
            heading: heading.into(),
            content: content.into(),
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub struct Accordion {
    id: SharedString,
    theme: ResolvedTheme,
    items: Vec<AccordionItem>,
    model: DisclosureModel,
    navigation: Option<AccordionNavigation>,
    header_focus_handles: Vec<FocusHandle>,
    on_toggle: Option<Box<ToggleListener>>,
}

impl Accordion {
    pub const KIND: ComponentKind = ComponentKind::Accordion;

    pub fn new(
        id: impl Into<SharedString>,
        items: Vec<AccordionItem>,
        theme: ResolvedTheme,
    ) -> Self {
        let mut model = DisclosureModel::new(items.len(), false);
        for (index, item) in items.iter().enumerate() {
            if item.disabled {
                model.disable(index);
            }
        }
        Self {
            id: id.into(),
            theme,
            items,
            model,
            navigation: None,
            header_focus_handles: Vec::new(),
            on_toggle: None,
        }
    }

    pub fn multiple(mut self, multiple: bool) -> Self {
        self.model = self.model.multiple(multiple);
        self
    }

    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.model = self.model.collapsible(collapsible);
        self
    }

    pub fn navigation(mut self, navigation: AccordionNavigation) -> Self {
        self.navigation = Some(navigation);
        self.model = self.model.navigation(Some(navigation));
        self
    }

    pub fn open_items(mut self, values: impl IntoIterator<Item = String>) -> Self {
        let indexes = values
            .into_iter()
            .filter_map(|value| self.items.iter().position(|item| item.value == value));
        self.model.set_open_items(indexes);
        self
    }

    pub fn on_toggle(
        mut self,
        listener: impl FnMut(&[String], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Box::new(listener));
        self
    }

    pub fn model(&self) -> &DisclosureModel {
        &self.model
    }

    fn emit(&mut self, actions: Vec<BehaviorAction>, window: &mut Window, cx: &mut Context<Self>) {
        if actions.is_empty() {
            return;
        }
        if actions
            .iter()
            .any(|action| matches!(action, BehaviorAction::OpenChanged(_)))
        {
            if let Some(listener) = &mut self.on_toggle {
                let open_values = self
                    .model
                    .open_items()
                    .into_iter()
                    .filter_map(|index| self.items.get(index).map(|item| item.value.clone()))
                    .collect::<Vec<_>>();
                listener(&open_values, window, cx);
            }
        }
        cx.notify();
    }

    fn toggle(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.model.set_active(index);
        let actions = self.model.toggle(index);
        self.emit(actions, window, cx);
    }
}

impl Render for Accordion {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id.clone();
        let colors = self.theme.colors;
        let navigation = self.navigation.is_some();
        while self.header_focus_handles.len() < self.items.len() {
            self.header_focus_handles.push(cx.focus_handle());
        }
        self.header_focus_handles.truncate(self.items.len());
        let mut root = div()
            .id(format!("{}-root", id))
            .flex()
            .flex_col()
            .w_full()
            .role(gpui::Role::Group);

        if navigation {
            root = root.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = match event.keystroke.key.to_ascii_lowercase().as_str() {
                    "arrowdown" | "down" => InteractionKey::ArrowDown,
                    "arrowup" | "up" => InteractionKey::ArrowUp,
                    "home" => InteractionKey::Home,
                    "end" => InteractionKey::End,
                    _ => return,
                };
                let previous_active = this.model.active();
                let actions = this.model.handle_key(key);
                if this.model.active() != previous_active {
                    if let Some(focus) = this
                        .model
                        .active()
                        .and_then(|index| this.header_focus_handles.get(index))
                    {
                        window.focus(focus, cx);
                    }
                }
                this.emit(actions, window, cx);
            }));
        }

        let mut children = Vec::with_capacity(self.items.len());
        let open_count = self.model.open_items().len();
        for (index, item) in self.items.iter().enumerate() {
            let open = self.model.is_open(index);
            let disabled = item.disabled;
            let disabled_focusable =
                !disabled && open && !self.model.is_collapsible() && open_count == 1;
            let unavailable = disabled || disabled_focusable;
            let label = item.heading.clone();
            let content = item.content.clone();
            let header_id = format!("{}-header-{}", id, index);
            let panel_id = format!("{}-panel-{}", id, index);
            let mut button = div()
                .id(header_id)
                .flex()
                .items_center()
                .gap(px(Spacing::SMALL))
                .w_full()
                .min_h(px(40.0))
                .px(px(Spacing::MEDIUM))
                .text_color(
                    if unavailable {
                        colors.foreground_disabled
                    } else {
                        colors.foreground1
                    }
                    .to_gpui(),
                )
                .bg(colors.background1.to_gpui())
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .aria_expanded(open)
                .when(open, |button| button.child("⌄"))
                .when(!open, |button| button.child("›"))
                .child(label.clone());

            if !disabled {
                button = button
                    .focusable()
                    .tab_stop(true)
                    .track_focus(&self.header_focus_handles[index])
                    .focus_visible(move |style| {
                        style.border_2().border_color(colors.focus_stroke.to_gpui())
                    });
            }
            if !unavailable {
                button = button.on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle(index, window, cx);
                }));
            }

            let heading = div()
                .id(format!("{}-heading-{}", id, index))
                .role(gpui::Role::Heading)
                .child(button);
            let mut item_root = div()
                .id(format!("{}-item-{}", id, index))
                .flex()
                .flex_col()
                .border_b_1()
                .border_color(colors.stroke2.to_gpui())
                .child(heading);
            if open {
                item_root = item_root.child(
                    div()
                        .id(panel_id)
                        .role(gpui::Role::Region)
                        .aria_label(format!("{} panel", label))
                        .px(px(Spacing::LARGE))
                        .py(px(Spacing::MEDIUM))
                        .text_color(colors.foreground1.to_gpui())
                        .child(content),
                );
            }
            children.push(item_root.into_any_element());
        }

        root.children(children)
    }
}
