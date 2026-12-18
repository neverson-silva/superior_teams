use std::rc::Rc;

use crate::ui::{
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{Context, FocusHandle, MouseButton, Render, Window, div, prelude::*, px, rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AboutDialogIntent {
    Closed,
}

/// Modal equivalent of the About dialog in AppWindow.qml.
pub struct AboutDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    action_handler: Option<Rc<dyn Fn(AboutDialogIntent)>>,
    focus_handle: Option<FocusHandle>,
    needs_focus: bool,
}

impl AboutDialog {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            action_handler: None,
            focus_handle: None,
            needs_focus: false,
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(AboutDialogIntent) + 'static,
    ) -> Self {
        let mut dialog = Self::new(theme, locale);
        dialog.action_handler = Some(Rc::new(handler));
        dialog
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(AboutDialogIntent) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale) {
        self.theme = theme;
        self.locale = locale;
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.visible = true;
        self.needs_focus = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        if let Some(handler) = &self.action_handler {
            handler(AboutDialogIntent::Closed);
        }
        cx.notify();
    }
}

impl Render for AboutDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.shared.about_dialog.AboutDialog");
        if !self.visible {
            return div().size_0().into_any_element();
        }

        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.needs_focus {
            window.focus(&focus_handle, cx);
            self.needs_focus = false;
        }

        let theme = self.theme;
        let locale = self.locale;
        div()
            .id("about-dialog")
            .absolute()
            .inset_0()
            .track_focus(&focus_handle)
            .focusable()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.close(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(360.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .p(px(20.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(theme)))
                    .bg(crate::ui::shared::modal_surface_color(theme))
                    .shadow(crate::ui::shared::modal_shadow(theme))
                    .text_color(rgb(theme.text))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(locale, "demo.aboutTitle", "Sobre")),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(12.))
                            .text_color(rgb(theme.text))
                            .child(format!(
                                "Superior Teams\n{}",
                                tr(
                                    locale,
                                    "demo.localDataNotice",
                                    "Interface local de demonstração. Dados e integrações estão simulados.",
                                )
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .id("about-dialog-ok")
                                    .px(px(14.))
                                    .py(px(7.))
                                    .rounded(px(4.))
                                    .bg(rgb(theme.brand))
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .text_size(px(11.))
                                    .cursor_pointer()
                                    .child(tr(locale, "common.ok", "OK"))
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}
