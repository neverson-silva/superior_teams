use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr, tr_args},
    teams::TeamTextField,
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, MouseButton, Render, SharedString, Window, div, prelude::*, px, rgb,
};
use std::{rc::Rc, time::Duration};

#[derive(Clone, PartialEq, Eq)]
pub enum QuickMeetingAction {
    Start { title: String },
    RequestShareLink { title: String },
    CopyLink { url: String },
    Close,
}

pub struct QuickMeetingDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub title_draft: String,
    pub link_visible: bool,
    pub link_copied: bool,
    pub pending: bool,
    pub share_pending: bool,
    pub join_url: String,
    pub share_issue: String,
    pub visible: bool,
    pub last_action: Option<QuickMeetingAction>,
    pub focused_field: bool,
    current_user_name: String,
    open_generation: u64,
    focus_on_open: bool,
    title_input: Option<Entity<TeamTextField>>,
    action_handler: Option<Rc<dyn Fn(QuickMeetingAction)>>,
    focus_handle: FocusHandle,
}

impl QuickMeetingDialog {
    pub fn new(theme: Theme, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            locale,
            title_draft: String::new(),
            link_visible: false,
            link_copied: false,
            pending: false,
            share_pending: false,
            join_url: String::new(),
            share_issue: String::new(),
            visible: false,
            last_action: None,
            focused_field: false,
            current_user_name: String::new(),
            open_generation: 0,
            focus_on_open: false,
            title_input: None,
            action_handler: None,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        cx: &mut Context<Self>,
        handler: impl Fn(QuickMeetingAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale, cx);
        view.action_handler = Some(Rc::new(handler));
        view
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(QuickMeetingAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    fn dispatch(&mut self, action: QuickMeetingAction, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
        cx.notify();
    }

    pub fn open(&mut self) {
        self.title_draft = self.default_meeting_title();
        self.link_visible = false;
        self.link_copied = false;
        self.pending = false;
        self.share_pending = false;
        self.join_url.clear();
        self.share_issue.clear();
        self.visible = true;
        self.open_generation = self.open_generation.wrapping_add(1);
        self.focused_field = true;
        self.focus_on_open = true;
        self.last_action = None;
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.link_visible = false;
        self.focus_on_open = false;
        self.dispatch(QuickMeetingAction::Close, cx);
    }

    pub fn set_current_user_name(&mut self, name: impl Into<String>) {
        let keep_default_title =
            self.title_draft.is_empty() || self.title_draft == self.default_meeting_title();
        self.current_user_name = name.into().trim().to_owned();
        if self.visible && keep_default_title {
            self.title_draft = self.default_meeting_title();
        }
    }

    fn default_meeting_title(&self) -> String {
        let name = self.current_user_name.trim();
        if name.is_empty() {
            tr(self.locale, "meeting.instantTitle", "Reunião instantânea").to_string()
        } else {
            tr_args(
                self.locale,
                "meeting.quickMeetingDefaultName",
                "Reunião com {name}",
                [("name", name)],
            )
            .to_string()
        }
    }

    pub fn set_share_result(&mut self, url: impl Into<String>, issue: impl Into<String>) {
        self.join_url = url.into();
        self.share_issue = issue.into();
        self.share_pending = false;
        self.link_visible = true;
        self.link_copied = false;
    }

    pub fn begin_share_request(&mut self) {
        self.join_url.clear();
        self.share_issue.clear();
        self.share_pending = true;
        self.link_visible = true;
        self.link_copied = false;
    }
}

impl Focusable for QuickMeetingDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for QuickMeetingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.calendar.quick_meeting_dialog.QuickMeetingDialog",
        );
        let t = self.theme;
        let locale = self.locale;
        if !self.visible {
            return div().size_0().into_any_element();
        }
        let theme = t;
        let pending = self.pending;
        let weak_self = cx.entity().downgrade();
        if self.title_input.is_none() {
            let initial = self.title_draft.clone();
            let change_weak = weak_self.clone();
            let submit_weak = weak_self.clone();
            self.title_input = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    theme,
                    locale,
                    "meeting.quickMeetingName",
                    "Nome da reunião",
                    initial,
                    Some(120),
                    32.,
                    rgb(theme.color_rgb("calendarQuickMeetingBackground")),
                    theme.color_rgb("calendarQuickMeetingControlBorder"),
                    !pending,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                if this.title_draft != text {
                                    this.title_draft = text;
                                    this.link_visible = false;
                                    this.link_copied = false;
                                    cx.notify();
                                }
                            });
                        }
                    },
                )
                .with_id("quick-meeting-title")
                .with_font_size(14.)
                .without_chrome()
                .with_horizontal_padding(8.)
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            let title = this.title_draft.trim().to_owned();
                            if !title.is_empty() && !this.pending {
                                this.pending = true;
                                this.visible = false;
                                this.dispatch(QuickMeetingAction::Start { title }, cx);
                            }
                        });
                    }
                })
            }));
        }
        let title_input = self.title_input.as_ref().unwrap().clone();
        let title_draft = self.title_draft.clone();
        let title_placeholder =
            tr(self.locale, "meeting.instantTitle", "Nome da reunião").to_string();
        title_input.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.set_colors(
                rgb(theme.color_rgb("calendarQuickMeetingBackground")),
                theme.color_rgb("calendarQuickMeetingControlBorder"),
                field_cx,
            );
            field.set_text(title_draft, field_cx);
            field.configure(!pending, Some(120), Some(title_placeholder), field_cx);
        });
        let title_focused = title_input.read(cx).is_focused(window);
        if self.focus_on_open {
            window.focus(&title_input.read(cx).focus_handle(), cx);
            self.focus_on_open = false;
        }
        let width = (window.bounds().size.width - px(32.)).min(px(600.));
        let title_is_empty = self.title_draft.trim().is_empty();
        let quick_meeting_background = t.color_rgb("calendarQuickMeetingBackground");
        let quick_meeting_control_border = t.color_rgb("calendarQuickMeetingControlBorder");
        let quick_meeting_link_background = t.color_rgb("calendarQuickMeetingLinkBackground");
        let quick_meeting_title =
            tr(self.locale, "meeting.quickMeetingTitle", "Reunir Agora").to_string();
        let open_generation = self.open_generation;
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::shared::modal_backdrop_color(self.theme))
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.visible = false;
                    this.dispatch(QuickMeetingAction::Close, cx);
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                if key == "escape" {
                    this.visible = false;
                    this.dispatch(QuickMeetingAction::Close, cx);
                }
            }))
            .child(
                div()
                    .w(width)
                    .max_w(px(600.))
                    .flex()
                    .flex_col()
                    .rounded(px(crate::ui::shared::MODAL_RADIUS))
                    .border_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(self.theme)))
                    .bg(crate::ui::shared::modal_surface_color(self.theme))
                    .shadow(crate::ui::shared::modal_shadow(self.theme))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(
                        div()
                            .pt(px(20.))
                            .pl(px(25.))
                            .pr(px(16.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .overflow_hidden()
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .child(crate::ui::chat::sidebar_label::label_with_weight(
                                        SharedString::from(quick_meeting_title),
                                        t.color_rgb("appText"),
                                        20.,
                                        -0.3,
                                        FontWeight::SEMIBOLD,
                                    )),
                            )
                            .child(
                                div()
                                    .id("quick-meeting-close")
                                    .w(px(32.))
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .hover(|style| style.bg(t.color("surface3")))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| {
                                            crate::ui::shared::StyledToolTip::new(
                                                t,
                                                tr(locale, "meeting.quickMeetingClose", "Fechar"),
                                            )
                                        })
                                        .into()
                                    })
                                    .when(self.pending, |this| this.opacity(0.55))
                                    .when(!self.pending, |this| this.cursor_pointer())
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if !this.pending {
                                                this.visible = false;
                                                this.dispatch(QuickMeetingAction::Close, cx);
                                            }
                                        }),
                                    )
                                    .child(fluent_icon(
                                        "DismissRegular",
                                        if t.is_dark { "light" } else { "dark" },
                                        18.,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(24.))
                            .mx(px(25.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().text_size(px(14.)).child(tr(
                                self.locale,
                                "meeting.quickMeetingName",
                                "Nome da reunião",
                            )))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(32.))
                                    .border_1()
                                    .border_color(rgb(if title_focused {
                                        t.color_rgb("appText")
                                    } else {
                                        quick_meeting_control_border
                                    }))
                                    .rounded(px(4.))
                                    .bg(rgb(quick_meeting_background))
                                    .when(self.pending, |this| this.opacity(0.55))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            if !this.pending {
                                                this.focused_field = true;
                                                if let Some(input) = &this.title_input {
                                                    window
                                                        .focus(&input.read(cx).focus_handle(), cx);
                                                }
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(title_input.clone()),
                            ),
                    )
                    .child(if self.link_visible {
                        div()
                            .h(px(38.))
                            .mx(px(25.))
                            .mt(px(8.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(quick_meeting_link_background))
                            .child(fluent_icon("LinkRegular", "muted", 14.))
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .text_color(rgb(if self.share_issue.is_empty() {
                                        t.muted
                                    } else {
                                        t.danger
                                    }))
                                    .child(if !self.share_issue.is_empty() {
                                        self.share_issue.clone()
                                    } else if self.share_pending {
                                        tr(
                                            self.locale,
                                            "meeting.quickMeetingCreatingLink",
                                            "Criando link…",
                                        )
                                        .to_string()
                                    } else {
                                        self.join_url.clone()
                                    }),
                            )
                            .child(
                                div().flex().gap(px(5.)).child(
                                    div()
                                        .px(px(10.))
                                        .py(px(7.))
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(rgb(t.line))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .hover(|style| style.bg(t.color("surface3")))
                                        .when(
                                            self.join_url.is_empty() || self.share_pending,
                                            |this| this.opacity(0.5),
                                        )
                                        .on_mouse_up(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if !this.join_url.is_empty() && !this.share_pending
                                                {
                                                    this.link_copied = true;
                                                    this.dispatch(
                                                        QuickMeetingAction::CopyLink {
                                                            url: this.join_url.clone(),
                                                        },
                                                        cx,
                                                    );
                                                }
                                            }),
                                        )
                                        .child(fluent_icon(
                                            if self.link_copied {
                                                "CheckmarkRegular"
                                            } else {
                                                "ClipboardRegular"
                                            },
                                            if self.link_copied {
                                                "brand"
                                            } else if t.is_dark {
                                                "light"
                                            } else {
                                                "dark"
                                            },
                                            13.,
                                        ))
                                        .child(if self.link_copied {
                                            tr(
                                                self.locale,
                                                "meeting.quickMeetingLinkCopied",
                                                "Link copiado",
                                            )
                                        } else {
                                            tr(
                                                self.locale,
                                                "meeting.quickMeetingCopyLink",
                                                "Copiar link",
                                            )
                                        }),
                                ),
                            )
                    } else {
                        div()
                    })
                    .child(if !self.share_issue.is_empty() && !self.link_visible {
                        div()
                            .text_color(rgb(t.danger))
                            .child(self.share_issue.clone())
                    } else {
                        div()
                    })
                    .child(
                        div()
                            .mt(px(20.))
                            .mx(px(25.))
                            .mb(px(34.))
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("quick-meeting-start")
                                    .role(gpui::Role::Button)
                                    .aria_label(tr(
                                        self.locale,
                                        "meeting.quickMeetingStart",
                                        "Iniciar reunião",
                                    ))
                                    .w(px(160.))
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.brand))
                                    .bg(rgb(t.brand))
                                    .hover(|style| style.bg(rgb(t.color_rgb("brandHover"))))
                                    .text_color(rgb(t.color_rgb("textOnAccent")))
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(title_is_empty || self.pending, |this| this.opacity(0.6))
                                    .when(!title_is_empty && !self.pending, |this| {
                                        this.cursor_pointer()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let title = this.title_draft.trim().to_owned();
                                        if !title.is_empty() && !this.pending {
                                            this.pending = true;
                                            this.visible = false;
                                            this.dispatch(QuickMeetingAction::Start { title }, cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(fluent_icon(
                                        "VideoRegular",
                                        if t.is_dark { "dark" } else { "light" },
                                        16.,
                                    ))
                                    .child(if self.pending {
                                        tr(
                                            self.locale,
                                            "meeting.quickMeetingStarting",
                                            "Iniciando…",
                                        )
                                        .to_string()
                                    } else {
                                        tr(
                                            self.locale,
                                            "meeting.quickMeetingStart",
                                            "Iniciar reunião",
                                        )
                                        .to_string()
                                    }),
                            )
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .min_w(px(180.))
                                    .max_w(px(266.))
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(quick_meeting_control_border))
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .hover(|style| style.bg(t.color("surface3")))
                                    .when(
                                        title_is_empty || self.pending || self.share_pending,
                                        |this| this.opacity(0.55),
                                    )
                                    .when(
                                        !title_is_empty && !self.pending && !self.share_pending,
                                        |this| this.cursor_pointer(),
                                    )
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let title = this.title_draft.trim().to_owned();
                                            if !title.is_empty()
                                                && !this.pending
                                                && !this.share_pending
                                            {
                                                this.share_pending = true;
                                                this.link_visible = true;
                                                this.link_copied = false;
                                                this.join_url.clear();
                                                this.share_issue.clear();
                                                this.dispatch(
                                                    QuickMeetingAction::RequestShareLink { title },
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child(fluent_icon(
                                        "LinkRegular",
                                        if t.is_dark { "dark" } else { "light" },
                                        18.,
                                    ))
                                    .child(if self.share_pending {
                                        tr(
                                            self.locale,
                                            "meeting.quickMeetingCreatingLink",
                                            "Criando link…",
                                        )
                                        .to_string()
                                    } else {
                                        tr(
                                            self.locale,
                                            "meeting.quickMeetingGetLink",
                                            "Obter link de compartilhamento",
                                        )
                                        .to_string()
                                    }),
                            ),
                    ),
            )
            .with_animation(
                ("quick-meeting-dialog-enter", open_generation),
                Animation::new(Duration::from_millis(240))
                    .with_easing(|progress| 1. - (1. - progress).powi(3)),
                |overlay, progress| overlay.opacity(progress),
            )
            .into_any_element()
    }
}
