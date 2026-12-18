use std::rc::Rc;

use crate::ui::{
    i18n::{Locale, tr},
    teams::{TeamTextArea, TeamTextField},
    theme::Theme,
};
use gpui::{
    Context, Entity, FocusHandle, Focusable, InteractiveElement, MouseButton, Render, Window, div,
    prelude::*, px, rgb,
};

#[derive(Clone, PartialEq, Eq)]
pub enum CalendarForwardIntent {
    Send {
        event_id: String,
        title: String,
        recipients: Vec<String>,
        comment: String,
    },
    Cancel,
}

pub struct CalendarForwardDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub event_id: String,
    pub event_title: String,
    pub recipients_text: String,
    pub comment: String,
    pub last_intent: Option<CalendarForwardIntent>,
    action_handler: Option<Rc<dyn Fn(CalendarForwardIntent)>>,
    focus_handle: FocusHandle,
    recipients_input: Option<Entity<TeamTextField>>,
    comment_input: Option<Entity<TeamTextArea>>,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
    needs_focus: bool,
}

impl CalendarForwardDialog {
    pub fn new(theme: Theme, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            event_id: String::new(),
            event_title: String::new(),
            recipients_text: String::new(),
            comment: String::new(),
            last_intent: None,
            action_handler: None,
            focus_handle: cx.focus_handle(),
            recipients_input: None,
            comment_input: None,
            previous_focus: None,
            was_visible: false,
            needs_focus: false,
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        cx: &mut Context<Self>,
        handler: impl Fn(CalendarForwardIntent) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale, cx);
        view.action_handler = Some(Rc::new(handler));
        view
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(CalendarForwardIntent) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn open(&mut self, title: impl Into<String>, event_id: impl Into<String>) {
        self.event_title = title.into();
        self.event_id = event_id.into();
        self.recipients_text.clear();
        self.comment.clear();
        self.needs_focus = true;
        self.visible = true;
        self.last_intent = None;
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.recipients_text.clear();
        self.comment.clear();
        self.needs_focus = false;
    }

    pub fn recipients(&self) -> Vec<String> {
        self.recipients_text
            .split(|character| matches!(character, ',' | ';' | '\n'))
            .map(str::trim)
            .filter(|address| !address.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }

    fn dispatch(&mut self, intent: CalendarForwardIntent, cx: &mut Context<Self>) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.action_handler {
            handler(intent);
        }
        cx.notify();
    }
}

impl Focusable for CalendarForwardDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CalendarForwardDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.calendar.calendar_forward_dialog.CalendarForwardDialog",
        );
        if !self.visible {
            if self.was_visible {
                if let Some(previous) = self.previous_focus.take()
                    && self.focus_handle.contains_focused(window, cx)
                {
                    window.focus(&previous, cx);
                }
                self.was_visible = false;
            }
            return div().size_0();
        }
        let t = self.theme;
        let locale = self.locale;
        if !self.was_visible {
            self.previous_focus = window.focused(cx);
            self.needs_focus = true;
        }
        self.was_visible = true;

        let weak_dialog = cx.entity().downgrade();
        if self.recipients_input.is_none() {
            let change_dialog = weak_dialog.clone();
            let cancel_dialog = weak_dialog.clone();
            self.recipients_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    t,
                    locale,
                    "calendar-menu.emailPlaceholder",
                    "E-mails separados por vírgula ou ponto e vírgula",
                    String::new(),
                    None,
                    38.,
                    rgb(t.surface2),
                    t.line,
                    true,
                    move |text, app| {
                        if let Some(dialog) = change_dialog.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.recipients_text = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("calendar-forward-recipients")
                .with_style(12., true)
                .with_cancel_handler(move |app| {
                    if let Some(dialog) = cancel_dialog.upgrade() {
                        dialog.update(app, |this, cx| {
                            this.close();
                            this.dispatch(CalendarForwardIntent::Cancel, cx);
                        });
                    }
                })
            }));
        }
        if self.comment_input.is_none() {
            let change_dialog = weak_dialog.clone();
            let cancel_dialog = weak_dialog.clone();
            self.comment_input = Some(cx.new(|area_cx| {
                TeamTextArea::new(
                    area_cx,
                    t,
                    locale,
                    "calendar-menu.optionalMessage",
                    "Mensagem opcional",
                    String::new(),
                    398.,
                    84.,
                    rgb(t.surface2),
                    t.line,
                    move |text, app| {
                        if let Some(dialog) = change_dialog.upgrade() {
                            dialog.update(app, |this, cx| {
                                this.comment = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("calendar-forward-comment")
                .with_text_metrics(12., 16.)
                .with_cancel_handler(move |app| {
                    if let Some(dialog) = cancel_dialog.upgrade() {
                        dialog.update(app, |this, cx| {
                            this.close();
                            this.dispatch(CalendarForwardIntent::Cancel, cx);
                        });
                    }
                })
            }));
        }

        let recipients_text = self.recipients_text.clone();
        let recipients_placeholder = tr(
            locale,
            "calendar-menu.emailPlaceholder",
            "E-mails separados por vírgula ou ponto e vírgula",
        )
        .to_string();
        let recipients_input = self.recipients_input.as_ref().unwrap().clone();
        recipients_input.update(cx, |field, field_cx| {
            field.set_theme_locale(t, locale, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.configure(true, None, Some(recipients_placeholder), field_cx);
            if field.text != recipients_text {
                field.set_text(recipients_text, field_cx);
            }
        });
        let comment_text = self.comment.clone();
        let comment_placeholder =
            tr(locale, "calendar-menu.optionalMessage", "Mensagem opcional").to_string();
        let comment_input = self.comment_input.as_ref().unwrap().clone();
        let input_width = (window.bounds().size.width - px(72.))
            .min(px(400.))
            .max(px(120.))
            .to_f64() as f32;
        comment_input.update(cx, |area, area_cx| {
            area.set_theme_locale(t, locale, area_cx);
            area.set_colors(rgb(t.surface2), t.line, area_cx);
            area.configure_placeholder(comment_placeholder, area_cx);
            area.configure_metrics(12., 16., 9., 8., area_cx);
            area.configure_size(input_width, 84., area_cx);
            if area.text != comment_text {
                area.set_text(comment_text, area_cx);
            }
        });
        if self.needs_focus {
            window.focus(&recipients_input.read(cx).focus_handle(), cx);
            self.needs_focus = false;
        }

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.close();
                    this.dispatch(CalendarForwardIntent::Cancel, cx);
                }
            }))
            .child(
                div()
                    .w((window.bounds().size.width - px(32.)).min(px(440.)))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p(px(20.))
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                    .bg(crate::ui::shared::modal_surface_color(t))
                    .shadow(crate::ui::shared::modal_shadow(t))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(
                                self.locale,
                                "calendar-menu.forwardInvite",
                                "Encaminhar convite",
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(t.text))
                            .w_full()
                            .child(self.event_title.clone()),
                    )
                    .child(recipients_input.into_any_element())
                    .child(comment_input.into_any_element())
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded_sm()
                                    .bg(rgb(t.surface2))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.close();
                                            this.dispatch(CalendarForwardIntent::Cancel, cx);
                                        }),
                                    )
                                    .child(tr(self.locale, "calendar-menu.cancel", "Cancelar")),
                            )
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded_sm()
                                    .bg(rgb(t.brand))
                                    .text_color(rgb(t.color_rgb("textOnAccent")))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let intent = CalendarForwardIntent::Send {
                                                event_id: this.event_id.clone(),
                                                title: this.event_title.clone(),
                                                recipients: this.recipients(),
                                                comment: this.comment.clone(),
                                            };
                                            this.close();
                                            this.dispatch(intent, cx);
                                        }),
                                    )
                                    .child(tr(self.locale, "calendar-menu.send", "Enviar")),
                            ),
                    ),
            )
    }
}
