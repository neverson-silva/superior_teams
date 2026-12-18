//! GPUI portal host for independently mounted overlay content.

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, KeyDownEvent, Render, Window, div, px};
use std::rc::Rc;

use super::ComponentKind;
use crate::{Color, ResolvedTheme, foundations::Spacing};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortalPosition {
    Top,
    #[default]
    Center,
    Bottom,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortalAppearance {
    #[default]
    Transparent,
    Backdrop,
    Dimmed,
}

type PortalBuilder = Rc<dyn Fn() -> AnyElement>;
struct PortalEntry {
    id: String,
    position: PortalPosition,
    appearance: PortalAppearance,
    dismissible: bool,
    content: PortalBuilder,
}

/// Root layer that should be mounted once near the top of an application's GPUI view tree.
/// Portals can be added from any owner through [`Portal::mount`].
pub struct PortalHost {
    id: String,
    theme: ResolvedTheme,
    entries: Vec<PortalEntry>,
    on_dismiss: Option<Box<dyn FnMut(&str, &mut App) + 'static>>,
}
impl PortalHost {
    pub fn new(id: impl Into<String>, theme: ResolvedTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            entries: Vec::new(),
            on_dismiss: None,
        }
    }
    pub fn on_dismiss(mut self, listener: impl FnMut(&str, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Box::new(listener));
        self
    }
    pub fn is_mounted(&self, id: &str) -> bool {
        self.entries.iter().any(|entry| entry.id == id)
    }
    pub fn mounted_ids(&self) -> Vec<&str> {
        self.entries.iter().map(|entry| entry.id.as_str()).collect()
    }
    pub fn dismiss(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.id == id && entry.dismissible)
        {
            self.entries.remove(index);
            if let Some(listener) = &mut self.on_dismiss {
                listener(id, cx);
            }
            cx.notify();
        }
    }
    pub fn dismiss_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .entries
            .iter()
            .filter(|entry| entry.dismissible)
            .map(|entry| entry.id.clone())
            .collect();
        self.entries.retain(|entry| !entry.dismissible);
        for id in ids {
            if let Some(listener) = &mut self.on_dismiss {
                listener(&id, cx);
            }
        }
        cx.notify();
    }
    fn mount(
        &mut self,
        id: String,
        position: PortalPosition,
        appearance: PortalAppearance,
        dismissible: bool,
        content: PortalBuilder,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = self.entries.iter_mut().find(|entry| entry.id == id) {
            existing.position = position;
            existing.appearance = appearance;
            existing.dismissible = dismissible;
            existing.content = content;
        } else {
            self.entries.push(PortalEntry {
                id,
                position,
                appearance,
                dismissible,
                content,
            });
        }
        cx.notify();
    }
    fn unmount(&mut self, id: &str, cx: &mut Context<Self>) {
        self.entries.retain(|entry| entry.id != id);
        cx.notify();
    }
}
impl Render for PortalHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let mut root = div()
            .id(self.id.clone())
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(Spacing::SMALL));
        for entry in &self.entries {
            let id = entry.id.clone();
            let dismissible = entry.dismissible;
            let appearance = entry.appearance;
            let backdrop = match appearance {
                PortalAppearance::Transparent => Color::TRANSPARENT,
                PortalAppearance::Backdrop => Color::rgba(0x00000066),
                PortalAppearance::Dimmed => Color::rgba(0x00000099),
            };
            let mut layer = div()
                .id(format!("portal-layer-{id}"))
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center();
            layer = match entry.position {
                PortalPosition::Top => layer.items_start().pt(px(Spacing::XXL)),
                PortalPosition::Center => layer,
                PortalPosition::Bottom => layer.items_end().pb(px(Spacing::XXL)),
            };
            if appearance != PortalAppearance::Transparent {
                let backdrop_id = id.clone();
                layer = layer.child(
                    div()
                        .id(format!("portal-backdrop-{id}"))
                        .absolute()
                        .inset_0()
                        .bg(backdrop.to_gpui())
                        .on_click(
                            cx.listener(move |this, _, _window, cx| this.dismiss(&backdrop_id, cx)),
                        ),
                );
            }
            let content = (entry.content)();
            let panel_id = id.clone();
            let panel = div()
                .id(format!("portal-content-{id}"))
                .role(gpui::Role::Dialog)
                .relative()
                .max_w_full()
                .max_h_full()
                .text_color(colors.foreground1.to_gpui())
                .child(content)
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _window, cx| {
                    if dismissible && event.keystroke.key.eq_ignore_ascii_case("escape") {
                        this.dismiss(&panel_id, cx);
                    }
                }));
            root = root.child(layer.child(panel));
        }
        root
    }
}

/// Mounts content into a [`PortalHost`] that is already present in the GPUI view tree.
pub struct Portal;
impl Portal {
    pub const KIND: ComponentKind = ComponentKind::Portal;
    pub fn mount<E: IntoElement + 'static>(
        host: &Entity<PortalHost>,
        id: impl Into<String>,
        position: PortalPosition,
        appearance: PortalAppearance,
        dismissible: bool,
        builder: impl Fn() -> E + 'static,
        app: &mut App,
    ) {
        let content: PortalBuilder = Rc::new(move || builder().into_any_element());
        host.update(app, |host, cx| {
            host.mount(id.into(), position, appearance, dismissible, content, cx)
        });
    }
    pub fn unmount(host: &Entity<PortalHost>, id: &str, app: &mut App) {
        host.update(app, |host, cx| host.unmount(id, cx));
    }
    pub fn unmount_all(host: &Entity<PortalHost>, app: &mut App) {
        host.update(app, |host, cx| {
            host.entries.clear();
            cx.notify();
        });
    }
}
