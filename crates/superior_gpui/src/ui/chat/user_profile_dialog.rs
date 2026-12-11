use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, FocusHandle, Focusable, InteractiveElement, MouseButton,
    ObjectFit, Render, Window, div, img, prelude::*, px, rgb,
};
use std::{rc::Rc, time::Duration};

#[derive(Clone, Debug)]
pub enum UserProfileDialogIntent {
    RetryRequested,
    ConversationRequested { chat_title: String },
}

type IntentHandler = Rc<dyn Fn(UserProfileDialogIntent)>;

pub struct UserProfileDialog {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub display_name: String,
    pub initials: String,
    pub chat_title: String,
    pub photo: Option<String>,
    pub presence: String,
    pub dialog_presence_text: String,
    pub email: String,
    pub department: String,
    pub job_title: String,
    pub active_tab: String,
    pub loading: bool,
    pub issue: Option<String>,
    organization_open: bool,
    focus_handle: Option<FocusHandle>,
    was_visible: bool,
    closing: bool,
    transition_generation: u64,
    on_intent: Option<IntentHandler>,
}
impl UserProfileDialog {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            visible: false,
            display_name: String::new(),
            initials: String::new(),
            chat_title: String::new(),
            photo: None,
            presence: String::new(),
            dialog_presence_text: String::new(),
            email: String::new(),
            department: String::new(),
            job_title: String::new(),
            active_tab: "overview".into(),
            loading: false,
            issue: None,
            organization_open: false,
            focus_handle: None,
            was_visible: false,
            closing: false,
            transition_generation: 0,
            on_intent: None,
        }
    }

    pub fn set_intent_handler(&mut self, on_intent: impl Fn(UserProfileDialogIntent) + 'static) {
        self.on_intent = Some(Rc::new(on_intent));
    }

    fn emit(&self, intent: UserProfileDialogIntent) {
        if let Some(handler) = &self.on_intent {
            handler(intent);
        }
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.closing || !self.was_visible {
            self.transition_generation = self.transition_generation.wrapping_add(1);
            self.was_visible = true;
            self.closing = false;
            self.organization_open = false;
            self.active_tab = "overview".into();
        }
        self.visible = true;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.closing {
            return;
        }
        self.visible = false;
        self.closing = true;
        self.transition_generation = self.transition_generation.wrapping_add(1);
        let generation = self.transition_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.transition_generation == generation && !this.visible {
                        this.closing = false;
                        this.was_visible = false;
                        this.organization_open = false;
                        this.active_tab = "overview".into();
                        cx.notify();
                    }
                });
            },
        )
        .detach();
        cx.notify();
    }
}

impl Focusable for UserProfileDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle
            .as_ref()
            .expect("profile dialog focus handle is initialized during render")
            .clone()
    }
}

impl Render for UserProfileDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.visible && (self.closing || !self.was_visible) {
            self.was_visible = true;
            self.closing = false;
            self.transition_generation = self.transition_generation.wrapping_add(1);
            self.organization_open = false;
            self.active_tab = "overview".into();
            window.focus(&focus_handle, cx);
        } else if !self.visible && self.was_visible && !self.closing {
            self.closing = true;
            self.transition_generation = self.transition_generation.wrapping_add(1);
            let generation = self.transition_generation;
            cx.spawn(
                async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    cx.background_executor()
                        .timer(Duration::from_millis(160))
                        .await;
                    let _ = view.update(cx, |this, cx| {
                        if this.transition_generation == generation && !this.visible {
                            this.closing = false;
                            this.was_visible = false;
                            this.organization_open = false;
                            this.active_tab = "overview".into();
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        if !self.visible && !self.closing {
            return div().size_0().into_any_element();
        }

        let t = self.theme;
        let l = self.locale;
        let generation = self.transition_generation;
        let closing = self.closing;
        let panel_width = (window.bounds().size.width / px(1.) * 0.76).min(720.);
        let panel_height = (window.bounds().size.height / px(1.) * 0.82).min(520.);
        let profile_name = if self.display_name.trim().is_empty() {
            tr(l, "profile-hover.unknownUser", "Pessoa desconhecida")
        } else {
            self.display_name.clone().into()
        };
        let avatar_color = if self.loading { t.surface2 } else { t.brand };
        let avatar_initials = if self.loading {
            "?".to_owned()
        } else {
            self.initials.clone()
        };
        let profile_photo = self.photo.clone();
        let profile_presence = self.presence.clone();
        let profile_chat_title = if self.chat_title.is_empty() {
            self.display_name.clone()
        } else {
            self.chat_title.clone()
        };

        let identity = div()
            .relative()
            .h(px(150.))
            .flex()
            .items_start()
            .gap(px(24.))
            .px(px(24.))
            .pt(px(20.))
            .pb(px(16.))
            .border_b_1()
            .border_color(rgb(t.line))
            .child(
                div()
                    .relative()
                    .size(px(88.))
                    .rounded_full()
                    .bg(rgb(avatar_color))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(22.))
                    .text_color(rgb(0xffffff))
                    .child(avatar_initials)
                    .when_some(profile_photo, |element, photo| {
                        element.child(
                            div()
                                .id("user-profile-avatar-photo")
                                .absolute()
                                .inset_0()
                                .rounded_full()
                                .overflow_hidden()
                                .child(
                                    img(super::resolve_chat_asset_path(&photo))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover),
                                ),
                        )
                    })
                    .when(!profile_presence.is_empty(), |element| {
                        element.child(super::presence_badge::render(t, &profile_presence))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(5.))
                    .pt(px(2.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(profile_name),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .mt(px(8.))
                            .text_color(rgb(t.muted))
                            .child(if !self.department.is_empty() {
                                self.department.clone()
                            } else {
                                self.job_title.clone()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .mt(px(8.))
                            .child(profile_action(
                                t,
                                l,
                                "ChatRegular",
                                "profile-open-chat",
                                "profile-hover.chat",
                                "Conversar",
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if !profile_chat_title.is_empty() {
                                        this.emit(UserProfileDialogIntent::ConversationRequested {
                                            chat_title: profile_chat_title.clone(),
                                        });
                                    }
                                    this.close(cx);
                                }),
                            ))
                            .child(profile_action(
                                t,
                                l,
                                "OrganizationRegular",
                                "profile-open-organization",
                                "profile-hover.org",
                                "Organograma",
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.organization_open = true;
                                    cx.notify();
                                }),
                            ))
                            .child(profile_action(
                                t,
                                l,
                                "VideoRegular",
                                "profile-video-unavailable",
                                "profile-hover.videoUnavailable",
                                "Chamada de vídeo indisponível",
                                true,
                                |_, _, _| {},
                            ))
                            .child(profile_action(
                                t,
                                l,
                                "CallRegular",
                                "profile-audio-unavailable",
                                "profile-hover.audioUnavailable",
                                "Chamada de áudio indisponível",
                                true,
                                |_, _, _| {},
                            ))
                            .child(profile_linkedin_action(t, l)),
                    ),
            )
            .child(
                div()
                    .id("user-profile-close")
                    .absolute()
                    .top(px(12.))
                    .right(px(12.))
                    .size(px(28.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|style| style.bg(rgb(t.surface2)))
                    .child(fluent_icon(
                        "DismissRegular",
                        if t.variant == crate::ui::theme::ThemeVariant::HighContrast {
                            "brand"
                        } else if t.is_dark {
                            "muted"
                        } else {
                            "light"
                        },
                        16.,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        let tabs = div()
            .flex()
            .items_center()
            .gap(px(24.))
            .h(px(45.))
            .px(px(24.))
            .border_b_1()
            .border_color(rgb(t.line))
            .child(profile_tab(
                self,
                cx,
                "overview",
                tr(l, "profile-hover.overview", "Visão geral"),
            ))
            .child(profile_tab(
                self,
                cx,
                "profile",
                tr(l, "profile-hover.profile", "Perfil"),
            ));

        let contact_value = |value: &str| {
            if self.loading {
                tr(l, "profile-hover.loadingContact", "Carregando…")
            } else if value.trim().is_empty() {
                tr(l, "profile-hover.noContactData", "Não informado")
            } else {
                value.to_owned().into()
            }
        };
        let body = if self.organization_open {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .py(px(20.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(l, "profile-hover.orgChart", "Organograma")),
                        )
                        .child(
                            div()
                                .id("profile-organization-back")
                                .px(px(10.))
                                .py(px(6.))
                                .text_size(px(11.))
                                .text_color(rgb(t.brand_bright))
                                .cursor_pointer()
                                .child(tr(l, "profile-hover.backToProfile", "Voltar ao perfil"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.organization_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(div().text_size(px(14.)).text_color(rgb(t.muted)).child(tr(
                    l,
                    "profile-hover.noOrg",
                    "O Teams não disponibilizou informações de organograma para esta pessoa.",
                )))
        } else if self.active_tab == "overview" {
            div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .py(px(20.))
                .child(profile_presence_card(
                    t,
                    l,
                    &self.presence,
                    &self.dialog_presence_text,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(
                                    l,
                                    "profile-hover.contactTitle",
                                    "Informações de contato",
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(24.))
                                .when(panel_width >= 648., |element| element.grid().grid_cols(3))
                                .when(panel_width < 648., |element| element.flex_col())
                                .child(profile_field_icon(
                                    t,
                                    l,
                                    "MailRegular",
                                    "profile-hover.email",
                                    "Email",
                                    &contact_value(&self.email),
                                    true,
                                ))
                                .child(profile_field_icon(
                                    t,
                                    l,
                                    "ChatRegular",
                                    "profile-hover.chat",
                                    "Conversar",
                                    &contact_value(&self.email),
                                    false,
                                ))
                                .child(profile_field_icon(
                                    t,
                                    l,
                                    "BriefcaseRegular",
                                    "profile-hover.department",
                                    "Departamento",
                                    &contact_value(&self.department),
                                    false,
                                )),
                        ),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .py(px(20.))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(l, "profile-hover.profile", "Perfil")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(24.))
                        .child(profile_field_icon(
                            t,
                            l,
                            "BriefcaseRegular",
                            "profile-hover.jobTitle",
                            "Cargo",
                            &contact_value(&self.job_title),
                            false,
                        ))
                        .child(profile_field_icon(
                            t,
                            l,
                            "BriefcaseRegular",
                            "profile-hover.department",
                            "Departamento",
                            &contact_value(&self.department),
                            false,
                        ))
                        .child(profile_field_icon(
                            t,
                            l,
                            "MailRegular",
                            "profile-hover.email",
                            "Email",
                            &contact_value(&self.email),
                            false,
                        )),
                )
        };

        let profile_issue = self.issue.clone();

        let panel = div()
            .flex()
            .flex_col()
            .w(px(panel_width))
            .h(px(panel_height))
            .max_w(px(720.))
            .max_h(px(520.))
            .rounded(px(8.))
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(identity)
            .child(tabs)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .id("user-profile-scroll-content")
                    .overflow_y_scroll()
                    .px(px(24.))
                    .when_some(profile_issue, |el, issue| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .py(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.))
                                        .text_color(rgb(t.danger))
                                        .child(issue),
                                )
                                .child(
                                    div()
                                        .id("user-profile-retry")
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(4.))
                                        .bg(rgb(t.surface2))
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .child(tr(l, "profile-hover.retry", "Tentar novamente"))
                                        .on_click(cx.listener(|this, _, _, _| {
                                            this.emit(UserProfileDialogIntent::RetryRequested);
                                        })),
                                ),
                        )
                    })
                    .child(body),
            );

        let panel = panel.with_animation(
            ("user-profile-panel", generation),
            Animation::new(if closing {
                Duration::from_millis(160)
            } else {
                Duration::from_millis(220)
            })
            .with_easing({
                let opening_easing = cubic_bezier_easing(0.16, 1.0, 0.3, 1.0);
                move |progress| {
                    if closing {
                        progress.powi(3)
                    } else {
                        opening_easing(progress)
                    }
                }
            }),
            move |element, progress| {
                let scale = if closing {
                    1.0 - 0.015 * progress
                } else {
                    0.985 + 0.015 * progress
                };
                if closing {
                    element
                        .w(px(panel_width * scale))
                        .h(px(panel_height * scale))
                        .opacity(1.0 - progress)
                        .mt(px(10.0 * progress))
                } else {
                    element
                        .w(px(panel_width * scale))
                        .h(px(panel_height * scale))
                        .opacity(progress)
                        .mt(px(10.0 * (1.0 - progress)))
                }
            },
        );
        let backdrop = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000066))
            .track_focus(&focus_handle)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let bounds = window.bounds();
                    let left = bounds.origin.x + (bounds.size.width - px(panel_width)) / 2.0;
                    let top = bounds.origin.y + (bounds.size.height - px(panel_height)) / 2.0;
                    let position = event.position;
                    let inside = position.x >= left
                        && position.x <= left + px(panel_width)
                        && position.y >= top
                        && position.y <= top + px(panel_height);
                    if !inside {
                        this.close(cx);
                    }
                }),
            )
            .child(panel)
            .with_animation(
                ("user-profile-backdrop", generation),
                Animation::new(Duration::from_millis(160))
                    .with_easing(cubic_bezier_easing(0.0, 0.0, 0.58, 1.0)),
                move |element, progress| {
                    element.opacity(if closing { 1.0 - progress } else { progress })
                },
            );
        backdrop.into_any_element()
    }
}

fn profile_action(
    theme: Theme,
    locale: Locale,
    icon: &'static str,
    id: &'static str,
    tooltip_key: &'static str,
    tooltip_fallback: &'static str,
    disabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    };
    div()
        .id(id)
        .size(px(28.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(theme.muted))
        .opacity(if disabled { 0.6 } else { 1.0 })
        .when(!disabled, |element| element.cursor_pointer())
        .when(!disabled, |element| {
            element.hover(|style| style.bg(rgb(theme.surface2)))
        })
        .child(fluent_icon(icon, tone, 16.))
        .tooltip(move |_, cx| {
            cx.new(|_| StyledToolTip::new(theme, tr(locale, tooltip_key, tooltip_fallback)))
                .into()
        })
        .on_click(move |event, window, cx| {
            if !disabled {
                on_click(event, window, cx);
            }
        })
}

fn profile_linkedin_action(theme: Theme, locale: Locale) -> impl IntoElement {
    div()
        .id("profile-linkedin-unavailable")
        .size(px(28.))
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(0x0a66c2))
        .opacity(0.6)
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(0xffffff))
        .child("in")
        .tooltip(move |_, cx| {
            cx.new(|_| {
                StyledToolTip::new(
                    theme,
                    tr(locale, "profile-hover.linkedin", "LinkedIn indisponível"),
                )
            })
            .into()
        })
}

fn profile_tab(
    dialog: &UserProfileDialog,
    cx: &mut Context<UserProfileDialog>,
    id: &'static str,
    label: impl Into<gpui::SharedString>,
) -> impl IntoElement {
    let active = !dialog.organization_open && dialog.active_tab == id;
    div()
        .id(gpui::SharedString::from(format!("user-profile-tab-{id}")))
        .h_full()
        .flex()
        .items_center()
        .border_b_2()
        .border_color(rgb(if active {
            dialog.theme.brand_bright
        } else {
            dialog.theme.surface
        }))
        .text_size(px(14.))
        .text_color(rgb(if active {
            dialog.theme.brand_bright
        } else {
            dialog.theme.text
        }))
        .cursor_pointer()
        .child(label.into())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.active_tab = id.into();
            this.organization_open = false;
            cx.notify();
        }))
}

fn profile_presence_card(
    theme: Theme,
    locale: Locale,
    presence: &str,
    dialog_presence_text: &str,
) -> impl IntoElement {
    let (key, fallback) = match presence {
        "available" | "online" => ("online", "online"),
        "busy" => ("busy", "busy"),
        "dnd" => ("dnd", "dnd"),
        "away" => ("away", "away"),
        _ => ("offline", "offline"),
    };
    let presence_for_badge = if presence.is_empty() {
        "unknown"
    } else {
        presence
    };
    let label = if dialog_presence_text.is_empty() {
        tr(locale, &format!("presence.status.{key}"), fallback)
    } else {
        dialog_presence_text.to_owned().into()
    };
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .p(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(theme.line))
        .child(
            div()
                .relative()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(super::presence_badge::render_sized(
                    theme,
                    presence_for_badge,
                    16.,
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "profile-hover.currentPresence",
                            "Presença atual do Teams",
                        )),
                ),
        )
}

fn profile_field_icon(
    theme: Theme,
    locale: Locale,
    icon: &'static str,
    key: &'static str,
    fallback: &'static str,
    value: &str,
    link: bool,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_start()
        .gap(px(16.))
        .child(fluent_icon(
            icon,
            if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                "brand"
            } else if theme.is_dark {
                "muted"
            } else {
                "light"
            },
            16.,
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, key, fallback)),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(rgb(if link { theme.brand_bright } else { theme.text }))
                        .child(value.to_owned()),
                ),
        )
}

fn cubic_bezier_easing(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 {
    move |x| {
        let x = x.clamp(0.0, 1.0);
        let mut t = x;
        for _ in 0..8 {
            let inverse = 1.0 - t;
            let sample = 3.0 * inverse * inverse * t * x1 + 3.0 * inverse * t * t * x2 + t * t * t;
            let slope = 3.0 * inverse * inverse * x1
                + 6.0 * inverse * t * (x2 - x1)
                + 3.0 * t * t * (1.0 - x2);
            if slope.abs() < 0.0001 {
                break;
            }
            t = (t - (sample - x) / slope).clamp(0.0, 1.0);
        }
        let inverse = 1.0 - t;
        3.0 * inverse * inverse * t * y1 + 3.0 * inverse * t * t * y2 + t * t * t
    }
}
