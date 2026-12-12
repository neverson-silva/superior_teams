use std::time::Duration;

use gpui::{
    Animation, AnimationExt, Context, Render, Window, div, linear_color_stop, linear_gradient,
    prelude::*, px, rgb,
};
use std::rc::Rc;

use crate::ui::{
    assets::image,
    i18n::{Locale, tr},
    theme::Theme,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthenticationIntent {
    SignIn,
    Reauthenticate,
    RetryStartup,
    OpenLoginBrowser(String),
    CancelSignIn,
    CompleteSignIn(String),
    Authenticated,
    Cancelled,
}

/// The sign-in surface from the Qt welcome flow, expressed as a native GPUI view.
/// The Microsoft login page is opened in a short-lived, separate GPUI window.
pub struct AuthenticationWindow {
    pub theme: Theme,
    pub locale: Locale,
    pub busy: bool,
    pub auth_error_code: i32,
    pub startup_error: Option<String>,
    pub auth_url: Option<String>,
    pub last_intent: Option<AuthenticationIntent>,
    intent_handler: Option<Rc<dyn Fn(AuthenticationIntent)>>,
}

impl AuthenticationWindow {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            busy: false,
            auth_error_code: 0,
            startup_error: None,
            auth_url: None,
            last_intent: None,
            intent_handler: None,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(AuthenticationIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(AuthenticationIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_auth_url(&mut self, auth_url: Option<String>, cx: &mut Context<Self>) {
        self.auth_url = auth_url;
        if let Some(url) = self.auth_url.clone() {
            self.emit_intent(AuthenticationIntent::OpenLoginBrowser(url));
        }
        cx.notify();
    }

    pub fn set_startup_state(
        &mut self,
        busy: bool,
        error_code: i32,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.busy = busy;
        self.auth_error_code = error_code;
        self.startup_error = error;
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<AuthenticationIntent> {
        self.last_intent.take()
    }

    fn emit_intent(&mut self, intent: AuthenticationIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn sign_in(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.auth_url.is_some() {
            return;
        }
        self.emit_intent(if self.auth_error_code == 8 {
            AuthenticationIntent::RetryStartup
        } else {
            AuthenticationIntent::SignIn
        });
        self.busy = true;
        cx.notify();
    }

    fn auth_error_message(&self) -> Option<String> {
        if self.auth_error_code <= 0 {
            return None;
        }

        if let Some(detail) = self
            .startup_error
            .as_deref()
            .filter(|detail| !detail.is_empty())
        {
            let Ok(issue) = serde_json::from_str::<serde_json::Value>(detail) else {
                return Some(
                    tr(
                        self.locale,
                        "errors.generic",
                        "Não foi possível concluir esta ação.",
                    )
                    .to_string(),
                );
            };
            let Some(key) = issue.get("key").and_then(serde_json::Value::as_str) else {
                return Some(
                    tr(
                        self.locale,
                        "errors.generic",
                        "Não foi possível concluir esta ação.",
                    )
                    .to_string(),
                );
            };
            let generic_error = tr(
                self.locale,
                "errors.generic",
                "Não foi possível concluir esta ação.",
            )
            .to_string();
            let mut message = tr(self.locale, key, &generic_error).to_string();
            if let Some(parameters) = issue.get("params").and_then(serde_json::Value::as_object) {
                for (name, value) in parameters {
                    let value = value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string());
                    message = message.replace(&format!("{{{name}}}"), &value);
                }
            }
            return Some(message);
        }

        let (key, fallback) = match self.auth_error_code {
            3 => (
                "startup.errors.auth_timeout",
                "A autenticação excedeu o tempo limite.",
            ),
            4 => (
                "startup.errors.auth_cancelled",
                "A autenticação foi cancelada.",
            ),
            5 => (
                "startup.errors.auth_required",
                "Entre com sua conta Microsoft para continuar.",
            ),
            6 => (
                "startup.errors.local_account_read_timeout",
                "Não foi possível ler a conta local a tempo. Tente novamente.",
            ),
            7 => (
                "startup.errors.browser_unavailable",
                "Não foi possível abrir o navegador do sistema.",
            ),
            8 => (
                "startup.genericError",
                "Não foi possível concluir a inicialização.",
            ),
            code if code > 0 => (
                "startup.genericError",
                "Ocorreu um erro ao iniciar o aplicativo.",
            ),
            _ => (
                "startup.genericError",
                "Ocorreu um erro ao iniciar o aplicativo.",
            ),
        };
        Some(tr(self.locale, key, fallback).to_string())
    }
}

impl Render for AuthenticationWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let canvas = theme.color_rgb("startupCanvas");
        let canvas2 = theme.color("startupCanvas2");
        let ink = theme.color_rgb("startupInk");
        let muted = theme.color_rgb("startupMuted");
        let brand = theme.color_rgb("startupBrand");
        let button_ink = theme.color_rgb("startupOnBrand");
        let danger = theme.color_rgb("startupDanger");
        let title = tr(
            self.locale,
            "startup.connectTitle",
            "Conectar ao SuperiorTeams",
        );
        let body = tr(
            self.locale,
            "startup.connectBody",
            "Entre com sua conta Microsoft para sincronizar seus chats e equipes.",
        );
        let signing_in = tr(self.locale, "startup.signingIn", "Entrando…");
        let busy_label = tr(self.locale, "startup.busy", "Conectando…");
        let sign_in = tr(self.locale, "startup.signIn", "Entrar com a Microsoft");
        let retry = tr(self.locale, "startup.retry", "Tentar novamente");
        let provider = tr(
            self.locale,
            "startup.provider",
            "Conectado ao Microsoft Teams",
        );
        let error_message = self.auth_error_message();
        let signing_in_now = self.busy || self.auth_url.is_some();
        let button_label = if signing_in_now {
            if self.auth_url.is_some() {
                signing_in.clone()
            } else {
                busy_label
            }
        } else if self.auth_error_code == 8 {
            retry
        } else {
            sign_in
        };

        div()
            .size_full()
            .font(crate::ui::theme::application_ui_font())
            .flex()
            .items_center()
            .justify_center()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(canvas), 0.0),
                linear_color_stop(canvas2, 1.0),
            ))
            .child(
                div()
                    .w(px(380.))
                    .h(px(590.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(0.))
                    .px(px(36.))
                    .py(px(32.))
                    .child(
                        div()
                            .mb(px(20.))
                            .child(image("microsoft-teams-startup.png", 76.0)),
                    )
                    .child(
                        div()
                            .mb(px(24.))
                            .text_size(px(29.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(ink))
                            .child("SuperiorTeams"),
                    )
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(ink))
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(9.))
                            .mb(px(24.))
                            .max_w(px(340.))
                            .text_center()
                            .text_size(px(12.))
                            .text_color(rgb(muted))
                            .child(body),
                    )
                    .child(
                        div()
                            .id("auth-sign-in")
                            .w(px(250.))
                            .h(px(42.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(rgb(brand))
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(button_ink))
                            .when(!signing_in_now, |this| {
                                this.cursor_pointer().hover(|style| {
                                    style.bg(rgb(theme.color_rgb("startupBrandHover")))
                                })
                            })
                            .when(signing_in_now, |this| this.opacity(0.65))
                            .on_click(cx.listener(Self::sign_in))
                            .child(button_label),
                    )
                    .when_some(error_message, |this, message| {
                        this.child(
                            div()
                                .mt(px(12.))
                                .max_w(px(350.))
                                .text_center()
                                .text_size(px(11.))
                                .text_color(rgb(danger))
                                .child(message),
                        )
                    })
                    .child(
                        div()
                            .mt(px(18.))
                            .mb(px(34.))
                            .text_size(px(10.))
                            .text_color(rgb(muted))
                            .child(if signing_in_now { signing_in } else { provider }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(div().size(px(6.)).rounded_full().bg(rgb(brand)))
                            .child(div().text_size(px(10.)).text_color(rgb(muted)).child(tr(
                                self.locale,
                                "startup.provider",
                                "Autenticação via Microsoft",
                            ))),
                    ),
            )
            .with_animation(
                "auth-window-enter",
                Animation::new(Duration::from_millis(220))
                    .with_easing(|delta| 1.0 - (1.0 - delta).powi(3)),
                |element, delta| element.opacity(delta),
            )
    }
}
