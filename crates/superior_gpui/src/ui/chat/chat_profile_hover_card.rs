use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};
use base64::Engine as _;
use gpui::{
    Context, FocusHandle, ImageSource, KeyDownEvent, MouseButton, ObjectFit, Render, SharedString,
    Window, div, img, prelude::*, px, rgb,
};
use std::{path::PathBuf, rc::Rc, sync::Arc};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoverProfile {
    pub id: String,
    pub chat_title: String,
    pub display_name: String,
    pub initials: String,
    pub tint: u32,
    pub photo: Option<String>,
    pub presence: String,
    pub presence_text: String,
    pub busy_until_text: String,
    pub working_hours_text: String,
    pub department: String,
    pub job_title: String,
    pub email: String,
    pub local_time: String,
    pub local_time_label: String,
}

#[derive(Clone, Debug)]
pub enum ChatProfileHoverCardIntent {
    ConversationRequested { chat_title: String },
    ProfileDetailsRequested { profile: HoverProfile, view: String },
    DismissRequested,
}

type IntentHandler = Rc<dyn Fn(ChatProfileHoverCardIntent)>;

/// Interactive profile card shown while hovering a direct conversation avatar.
/// Quick messages and the organization preview are local demo state; navigation
/// actions are returned to the shell through the typed intent handler.
pub struct ChatProfileHoverCard {
    pub theme: Theme,
    pub locale: Locale,
    pub profile: HoverProfile,
    pub profile_loading: bool,
    pub profile_issue: String,
    pub quick_message_draft: String,
    pub quick_message_status: String,
    pub organization_view: bool,
    pub more_details_visible: bool,
    on_intent: Option<IntentHandler>,
    quick_message_focus: Option<FocusHandle>,
    /// Decoded `data:` photo keyed by its source string, so render does not
    /// decode the same profile photo again on every frame.
    photo_image: Option<(String, Option<Arc<gpui::Image>>)>,
}

impl ChatProfileHoverCard {
    pub fn new(theme: Theme, locale: Locale, profile: HoverProfile) -> Self {
        Self {
            theme,
            locale,
            profile,
            profile_loading: false,
            profile_issue: String::new(),
            quick_message_draft: String::new(),
            quick_message_status: String::new(),
            organization_view: false,
            more_details_visible: false,
            on_intent: None,
            quick_message_focus: None,
            photo_image: None,
        }
    }

    /// Resolve the profile photo like QML `Image { source: Qt.resolvedUrl(photo) }`.
    /// Graph photos arrive as `data:` URLs, which `gpui::img` would otherwise
    /// send to the HTTP client; local `file:` URLs are opened as paths.
    fn photo_source(&mut self, photo: &str) -> Option<ImageSource> {
        let photo = photo.trim();
        if photo.is_empty() {
            return None;
        }
        if let Some(data_url) = photo.strip_prefix("data:") {
            if self.photo_image.as_ref().map(|(key, _)| key.as_str()) != Some(photo) {
                self.photo_image = Some((photo.to_owned(), decode_data_url_image(data_url)));
            }
            return self
                .photo_image
                .as_ref()
                .and_then(|(_, image)| image.clone())
                .map(ImageSource::from);
        }
        let resolved = super::resolve_chat_asset_path(photo);
        if let Ok(url) = url::Url::parse(&resolved)
            && url.scheme() == "file"
        {
            return url.to_file_path().ok().map(ImageSource::from);
        }
        if PathBuf::from(&resolved).is_absolute() {
            return Some(ImageSource::from(PathBuf::from(resolved)));
        }
        Some(ImageSource::from(resolved))
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        profile: HoverProfile,
        on_intent: impl Fn(ChatProfileHoverCardIntent) + 'static,
    ) -> Self {
        let mut card = Self::new(theme, locale, profile);
        card.on_intent = Some(Rc::new(on_intent));
        card
    }

    pub fn set_action_handler(&mut self, on_intent: impl Fn(ChatProfileHoverCardIntent) + 'static) {
        self.on_intent = Some(Rc::new(on_intent));
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale) {
        self.theme = theme;
        self.locale = locale;
    }

    pub fn set_profile(&mut self, profile: HoverProfile, cx: &mut Context<Self>) {
        self.profile = profile;
        cx.notify();
    }

    pub fn notify_dismissed(&self) {
        self.emit(ChatProfileHoverCardIntent::DismissRequested);
    }

    fn emit(&self, intent: ChatProfileHoverCardIntent) {
        if let Some(handler) = &self.on_intent {
            handler(intent);
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.quick_message_draft.clear();
        self.quick_message_status.clear();
        self.organization_view = false;
        self.more_details_visible = false;
        self.emit(ChatProfileHoverCardIntent::DismissRequested);
        cx.notify();
    }

    fn request_conversation(&mut self, cx: &mut Context<Self>) {
        let chat_title = if self.profile.chat_title.is_empty() {
            self.profile.display_name.clone()
        } else {
            self.profile.chat_title.clone()
        };
        if !chat_title.is_empty() {
            self.emit(ChatProfileHoverCardIntent::ConversationRequested { chat_title });
        }
        self.dismiss(cx);
    }

    fn request_profile_details(&mut self, view: &str, cx: &mut Context<Self>) {
        self.emit(ChatProfileHoverCardIntent::ProfileDetailsRequested {
            profile: self.profile.clone(),
            view: view.to_owned(),
        });
        self.dismiss(cx);
    }

    fn send_quick_message(&mut self, cx: &mut Context<Self>) {
        if self.quick_message_draft.trim().is_empty() {
            return;
        }
        self.quick_message_draft.clear();
        self.quick_message_status = tr(
            self.locale,
            "profile-hover.quickMessageSent",
            "Mensagem enviada",
        )
        .to_string();
        cx.notify();
    }

    fn edit_quick_message(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "backspace" => {
                self.quick_message_draft.pop();
                self.quick_message_status.clear();
            }
            "enter" | "return" => {
                self.send_quick_message(cx);
                return;
            }
            _ if !event.keystroke.modifiers.control
                && !event.keystroke.modifiers.platform
                && let Some(character) = event.keystroke.key_char.as_ref() =>
            {
                self.quick_message_draft.push_str(character);
                self.quick_message_status.clear();
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Render for ChatProfileHoverCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.quick_message_focus.is_none() {
            self.quick_message_focus = Some(cx.focus_handle());
        }
        let theme = self.theme;
        let locale = self.locale;
        let profile = self.profile.clone();
        let photo_source = profile
            .photo
            .as_deref()
            .and_then(|photo| self.photo_source(photo));
        let quick_message_focus = self
            .quick_message_focus
            .clone()
            .expect("quick message focus initialized");
        let org_view = self.organization_view;
        let presence_label = presence_label(locale, &profile.presence);

        let avatar = div()
            .relative()
            .size(px(72.))
            .rounded_full()
            .bg(rgb(profile.tint))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(20.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(0xffffff))
            .child(profile.initials.clone())
            .when_some(photo_source, |element, photo| {
                element.child(
                    div()
                        .id("profile-hover-avatar-photo")
                        .absolute()
                        .size_full()
                        .rounded_full()
                        .overflow_hidden()
                        .child(img(photo).size_full().object_fit(ObjectFit::Cover)),
                )
            })
            .when(!profile.presence.is_empty(), |element| {
                element.child(presence_badge(theme, &profile.presence))
            });

        let header = div()
            .flex()
            .flex_col()
            .h(px(151.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(100.))
                    .px(px(24.))
                    .pt(px(12.))
                    .gap(px(20.))
                    .child(avatar)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.color_rgb("chatRowUnread")))
                                    .child(profile.display_name.clone()),
                            )
                            .child(div().text_size(px(12.)).text_color(rgb(theme.muted)).child(
                                if !profile.department.is_empty() {
                                    profile.department.clone()
                                } else {
                                    profile.job_title.clone()
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(45.))
                    .px(px(24.))
                    .gap(px(6.))
                    .child(icon_button(
                        "profile-hover-chat",
                        "ChatRegular",
                        locale,
                        "profile-hover.chat",
                        "Conversar",
                        theme,
                        true,
                        cx.listener(|this, _, _, cx| this.request_conversation(cx)),
                    ))
                    .child(icon_button(
                        "profile-hover-org",
                        "OrganizationRegular",
                        locale,
                        "profile-hover.org",
                        "Ver perfil e organograma",
                        theme,
                        true,
                        cx.listener(|this, _, _, cx| {
                            this.organization_view = true;
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "profile-hover-video-disabled",
                        "VideoRegular",
                        locale,
                        "profile-hover.videoUnavailable",
                        "Chamada de vídeo indisponível",
                        theme,
                        false,
                        cx.listener(|_, _, _, _| {}),
                    ))
                    .child(icon_button(
                        "profile-hover-audio-disabled",
                        "CallRegular",
                        locale,
                        "profile-hover.audioUnavailable",
                        "Chamada de áudio indisponível",
                        theme,
                        false,
                        cx.listener(|_, _, _, _| {}),
                    ))
                    .child(linkedin_button(theme, locale)),
            );

        let quick_message_input = quick_message_input(
            theme,
            locale,
            &self.quick_message_draft,
            &quick_message_focus,
            cx.listener(Self::edit_quick_message),
        );
        let presence_detail = presence_detail(theme, locale, &profile, &presence_label);

        let organization_body = div()
            .id("profile-hover-organization")
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(text_button(
                "profile-hover-back",
                tr(locale, "profile-hover.backToProfile", "Voltar ao perfil"),
                theme,
                cx.listener(|this, _, _, cx| {
                    this.organization_view = false;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.color_rgb("chatRowUnread")))
                    .child(tr(locale, "profile-hover.orgChart", "Organograma")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(54.))
                    .px(px(10.))
                    .gap(px(9.))
                    .rounded(px(4.))
                    .bg(rgb(theme.surface2))
                    .child(small_avatar(&profile))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(profile.display_name.clone())
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(locale, "profile-hover.thisPerson", "Esta pessoa")),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        locale,
                        "profile-hover.noOrg",
                        "O Teams não disponibilizou informações de organograma para esta pessoa.",
                    )),
            );

        let profile_body = div()
            .id("profile-hover-details")
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(quick_message_input)
                    .child(icon_button(
                        "profile-hover-send-quick-message",
                        "SendRegular",
                        locale,
                        "profile-hover.sendQuickMessage",
                        "Enviar mensagem",
                        theme,
                        !self.quick_message_draft.trim().is_empty(),
                        cx.listener(|this, _, _, cx| this.send_quick_message(cx)),
                    )),
            )
            .when(!self.quick_message_status.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.success))
                        .child(self.quick_message_status.clone()),
                )
            })
            .when(!self.profile_issue.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.danger))
                        .child(self.profile_issue.clone()),
                )
            })
            .child(presence_detail)
            .child(text_button(
                "profile-hover-profile-details",
                format!("{}  ›", tr(locale, "profile-hover.profile", "Perfil")),
                theme,
                cx.listener(|this, _, _, cx| this.request_profile_details("profile", cx)),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(fluent_icon("MailRegular", icon_tone(theme), 16.))
                    .child(if profile.email.is_empty() {
                        tr(locale, "profile-hover.notProvided", "Não informado")
                    } else {
                        profile.email.clone().into()
                    })
                    .text_size(px(11.))
                    .text_color(rgb(if profile.email.is_empty() {
                        theme.muted
                    } else {
                        theme.brand_bright
                    })),
            )
            .when(
                !profile.department.is_empty()
                    && !profile.job_title.is_empty()
                    && profile.department != profile.job_title,
                |element| {
                    element.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(fluent_icon("BriefcaseRegular", icon_tone(theme), 16.))
                            .child(profile.job_title.clone())
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted)),
                    )
                },
            )
            .child(text_button(
                "profile-hover-show-more",
                tr(locale, "profile-hover.showMore", "Mostrar mais"),
                theme,
                cx.listener(|this, _, _, cx| this.request_profile_details("overview", cx)),
            ))
            .child(div().h(px(1.)).bg(rgb(theme.line)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(linkedin_badge(theme))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.color_rgb("chatRowUnread")))
                            .child(tr(locale, "profile-hover.linkedinTitle", "LinkedIn")),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(tr(locale, "profile-hover.notProvided", "Não informado")),
            )
            .when(self.profile_loading, |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "profile-hover.loadingContact", "Carregando…")),
                )
            });

        let content = div()
            .id("profile-hover-body")
            .flex()
            .flex_col()
            .gap(px(12.))
            .w_full()
            .p(px(14.))
            .when(org_view, |element| element.child(organization_body))
            .when(!org_view, |element| element.child(profile_body));

        div()
            .id("chat-profile-hover-card")
            .flex()
            .flex_col()
            .w(px(340.))
            .h(px(447.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.color_rgb("profileDialogBorder")))
            .bg(rgb(theme.color_rgb("profileDialogBackground")))
            .shadow_lg()
            .child(header)
            .child(
                div()
                    .id("profile-hover-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(content),
            )
            .when(!self.profile_loading, |element| element)
    }
}

fn icon_tone(theme: Theme) -> &'static str {
    if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    }
}

fn presence_label(locale: Locale, presence: &str) -> SharedString {
    let (key, fallback) = match presence {
        "available" | "online" => ("online", "Disponível"),
        "busy" => ("busy", "Ocupado"),
        "dnd" => ("dnd", "Não incomodar"),
        "away" => ("away", "Ausente"),
        "offline" => ("offline", "Aparecer offline"),
        _ => {
            return tr(
                locale,
                "profile-hover.presenceUnavailable",
                "Presença indisponível",
            );
        }
    };
    tr(locale, &format!("presence.status.{key}"), fallback)
}

fn presence_badge(theme: Theme, presence: &str) -> impl IntoElement {
    let ring_color = theme.color_rgb("profileDialogBackground");
    div()
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(24.))
        .rounded_full()
        .bg(rgb(ring_color))
        .flex()
        .items_center()
        .justify_center()
        .child(super::presence_badge::badge(
            theme, presence, 20., ring_color,
        ))
}

fn small_avatar(profile: &HoverProfile) -> impl IntoElement {
    div()
        .size(px(34.))
        .rounded_full()
        .bg(rgb(profile.tint))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(0xffffff))
        .child(profile.initials.clone())
}

fn presence_detail(
    theme: Theme,
    locale: Locale,
    profile: &HoverProfile,
    presence_label: &str,
) -> impl IntoElement {
    let presence_text = if !profile.presence_text.is_empty() {
        profile.presence_text.clone()
    } else {
        presence_label.to_owned()
    };
    let local_time = if !profile.local_time_label.is_empty() {
        profile.local_time_label.clone()
    } else if !profile.local_time.is_empty() {
        tr(
            locale,
            "profile-hover.localTime",
            "{time} · Seu horário local",
        )
        .replace("{time}", &profile.local_time)
    } else {
        tr(
            locale,
            "profile-hover.localTime",
            "{time} · Seu horário local",
        )
        .replace("{time}", "09:41")
    };
    div()
        .flex()
        .flex_col()
        .border_1()
        .border_color(rgb(theme.color_rgb("chatRowHoverBorder")))
        .rounded(px(2.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(8.))
                .child(super::presence_badge::badge(
                    theme,
                    &profile.presence,
                    16.,
                    theme.color_rgb("surface1"),
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.color_rgb("chatRowUnread")))
                                .child(presence_text),
                        )
                        .when(!profile.busy_until_text.is_empty(), |element| {
                            element.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(profile.busy_until_text.clone()),
                            )
                        })
                        .when(!profile.working_hours_text.is_empty(), |element| {
                            element.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(profile.working_hours_text.clone()),
                            )
                        })
                        .when(
                            profile.busy_until_text.is_empty()
                                && profile.working_hours_text.is_empty()
                                && !profile.presence.is_empty()
                                && profile.presence != "offline",
                            |element| {
                                element.child(
                                    div().text_size(px(12.)).text_color(rgb(theme.muted)).child(
                                        tr(
                                            locale,
                                            "profile-hover.currentPresence",
                                            "Presença atual do Teams",
                                        ),
                                    ),
                                )
                            },
                        ),
                ),
        )
        .child(div().h(px(1.)).bg(rgb(theme.line)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(9.))
                .child(fluent_icon("ClockRegular", icon_tone(theme), 16.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.text))
                        .child(local_time),
                ),
        )
}

fn quick_message_input(
    theme: Theme,
    locale: Locale,
    value: &str,
    focus: &FocusHandle,
    on_key_down: impl Fn(&KeyDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let focus_on_click = focus.clone();
    div()
        .id("profile-hover-quick-message-input")
        .track_focus(focus)
        .flex_1()
        .h(px(32.))
        .px(px(8.))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.color_rgb("profileQuickMessageBackground")))
        .text_size(px(12.))
        .text_color(rgb(if value.is_empty() {
            theme.muted
        } else {
            theme.text
        }))
        .child(if value.is_empty() {
            tr(
                locale,
                "profile-hover.quickMessage",
                "Enviar uma mensagem rápida",
            )
        } else {
            value.to_owned().into()
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus_on_click, cx);
        })
        .on_key_down(on_key_down)
}

fn icon_button(
    id: &'static str,
    icon: &'static str,
    locale: Locale,
    label_key: &'static str,
    fallback: &'static str,
    theme: Theme,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(32.))
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .opacity(if enabled { 1. } else { 0.55 })
        .when(enabled, |element| element.cursor_pointer())
        .when(enabled, |element| {
            element.hover(|style| style.bg(rgb(theme.color_rgb("brandWash"))))
        })
        .child(fluent_icon(icon, icon_tone(theme), 17.))
        .tooltip(move |_, cx| {
            cx.new(|_| {
                crate::ui::shared::StyledToolTip::new(theme, tr(locale, label_key, fallback))
            })
            .into()
        })
        .on_click(on_click)
}

fn linkedin_button(theme: Theme, locale: Locale) -> impl IntoElement {
    div()
        .id("profile-hover-linkedin-disabled")
        .size(px(32.))
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.55)
        .child(linkedin_badge(theme))
        .tooltip(move |_, cx| {
            cx.new(|_| {
                crate::ui::shared::StyledToolTip::new(
                    theme,
                    tr(locale, "profile-hover.linkedin", "LinkedIn indisponível"),
                )
            })
            .into()
        })
}

fn linkedin_badge(theme: Theme) -> impl IntoElement {
    div()
        .size(px(16.))
        .rounded(px(2.))
        .bg(rgb(theme.color_rgb("linkedinBrand")))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(0xffffff))
        .child("in")
}

fn text_button(
    id: &'static str,
    label: impl Into<SharedString>,
    theme: Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(id)
        .py(px(3.))
        .text_size(px(11.))
        .text_color(rgb(theme.brand_bright))
        .cursor_pointer()
        .child(label)
        .on_click(on_click)
}

/// Resolve a projected profile photo (`data:` URL, `file:` URL or bundled
/// path) into a GPUI image source, decoding each `data:` URL at most once per
/// cache entry. Shared by chat surfaces that show the same Qt `Image` sources.
pub(super) fn chat_photo_source(
    photo: &str,
    decoded: &mut std::collections::HashMap<String, Option<Arc<gpui::Image>>>,
) -> Option<ImageSource> {
    let photo = photo.trim();
    if photo.is_empty() {
        return None;
    }
    if let Some(data_url) = photo.strip_prefix("data:") {
        return decoded
            .entry(photo.to_owned())
            .or_insert_with(|| decode_data_url_image(data_url))
            .clone()
            .map(ImageSource::from);
    }
    let resolved = super::resolve_chat_asset_path(photo);
    if let Ok(url) = url::Url::parse(&resolved)
        && url.scheme() == "file"
    {
        return url.to_file_path().ok().map(ImageSource::from);
    }
    if PathBuf::from(&resolved).is_absolute() {
        return Some(ImageSource::from(PathBuf::from(resolved)));
    }
    Some(ImageSource::from(resolved))
}

/// Decode the payload after `data:` (`<mime>;base64,<bytes>`) into an encoded
/// GPUI image; GPUI decodes the pixels asynchronously through its image cache.
fn decode_data_url_image(data_url: &str) -> Option<Arc<gpui::Image>> {
    let (header, payload) = data_url.split_once(',')?;
    let mut parts = header.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    if !parts.any(|part| part.trim().eq_ignore_ascii_case("base64")) {
        return None;
    }
    let format = gpui::ImageFormat::from_mime_type(&mime)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .ok()?;
    Some(Arc::new(gpui::Image::from_bytes(format, bytes)))
}
