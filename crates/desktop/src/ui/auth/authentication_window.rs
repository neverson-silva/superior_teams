use std::{cell::RefCell, rc::Rc, time::Duration};

use super::native_login_browser::{BrowserEvents, NativeLoginBrowser};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, FocusHandle, FontWeight, ObjectFit, Render,
    SharedString, Stateful, Transformation, Window, div, prelude::*, px, rgb, svg,
};

use crate::domain::account::AccountKind;
use crate::ui::{
    assets::{asset_path, fluent_icon},
    i18n::{Locale, tr},
    theme::{APP_WINDOW_CORNER_RADIUS_POINTS, Theme},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthenticationIntent {
    SelectAccountKind(AccountKind),
    SignIn,
    RestartSignIn,
    Reauthenticate,
    ReconnectTeams,
    RetryStartup,
    OpenLoginBrowser,
    CompleteSignIn(String),
    LoginBrowserFailed,
    CancelSignIn,
    Authenticated,
    Cancelled,
}

/// Native authentication shell. Its temporary system WebView exists only while
/// an interactive Microsoft login is pending; the rest of the app stays GPUI.
pub struct AuthenticationWindow {
    pub theme: Theme,
    pub locale: Locale,
    pub busy: bool,
    pub auth_error_code: i32,
    pub startup_error: Option<String>,
    pub auth_url: Option<String>,
    pub user_code: Option<String>,
    pub verification_uri: Option<String>,
    pub reauth: bool,
    pub account_kind: AccountKind,
    completed: bool,
    browser: Option<NativeLoginBrowser>,
    browser_pump: Option<gpui::Task<()>>,
    browser_events: Rc<RefCell<BrowserEvents>>,
    browser_init_scheduled: bool,
    browser_callback_received: bool,
    focus: FocusHandle,
    pub last_intent: Option<AuthenticationIntent>,
    intent_handler: Option<Rc<dyn Fn(AuthenticationIntent)>>,
}

impl AuthenticationWindow {
    pub fn new(theme: Theme, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            locale,
            busy: false,
            auth_error_code: 0,
            startup_error: None,
            auth_url: None,
            user_code: None,
            verification_uri: None,
            reauth: false,
            account_kind: crate::infrastructure::local::instance_account_kind(),
            completed: false,
            browser: None,
            browser_pump: None,
            browser_events: Rc::new(RefCell::new(BrowserEvents::default())),
            browser_init_scheduled: false,
            browser_callback_received: false,
            focus: cx.focus_handle(),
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

    pub fn set_login_details(
        &mut self,
        browser_url: Option<String>,
        user_code: Option<String>,
        verification_uri: Option<String>,
        reauth: bool,
        cx: &mut Context<Self>,
    ) {
        if self.auth_url != browser_url {
            self.shutdown_browser();
            self.browser_callback_received = false;
        }
        self.auth_url = browser_url;
        self.user_code = user_code;
        self.verification_uri = verification_uri;
        self.reauth = reauth;
        cx.notify();
    }

    pub fn set_startup_state(
        &mut self,
        busy: bool,
        error_code: i32,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if error_code != 0 {
            self.completed = false;
            self.shutdown_browser();
        }
        self.busy = busy;
        self.auth_error_code = error_code;
        self.startup_error = error;
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<AuthenticationIntent> {
        self.last_intent.take()
    }

    fn emit_intent(&mut self, intent: AuthenticationIntent) {
        // Do not retain a one-time authorization code in the reusable view.
        self.last_intent = if matches!(intent, AuthenticationIntent::CompleteSignIn(_)) {
            None
        } else {
            Some(intent.clone())
        };
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn sign_in(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.completed {
            return;
        }
        self.busy = true;
        self.startup_error = None;
        self.user_code = None;
        self.auth_url = None;
        self.verification_uri = None;
        let intent = if self.reauth {
            AuthenticationIntent::Reauthenticate
        } else if self.auth_error_code > 0 {
            AuthenticationIntent::RestartSignIn
        } else {
            AuthenticationIntent::SignIn
        };
        self.auth_error_code = 0;
        self.emit_intent(intent);
        cx.notify();
    }

    fn open_browser(&mut self, _: &gpui::ClickEvent, _: &mut Window, _: &mut Context<Self>) {
        if !self.completed && self.auth_url.is_some() {
            self.emit_intent(AuthenticationIntent::OpenLoginBrowser);
        }
    }

    pub(crate) fn set_completed(&mut self, completed: bool, cx: &mut Context<Self>) {
        self.completed = completed;
        if completed {
            self.shutdown_browser();
        }
        cx.notify();
    }

    /// Drop native resources even though the reusable GPUI entity outlives its window.
    pub(crate) fn shutdown_browser(&mut self) {
        self.browser_pump.take();
        self.browser.take();
        self.browser_events.borrow_mut().callback.take();
        self.browser_init_scheduled = false;
    }

    pub(crate) fn focus_browser(&self) {
        if let Some(browser) = &self.browser {
            browser.focus();
        }
    }

    pub(crate) fn received_browser_callback(&mut self) {
        self.browser_callback_received = true;
        self.shutdown_browser();
    }

    fn create_browser(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.completed
            || self.auth_error_code != 0
            || self.browser_callback_received
            || self.auth_url.as_deref() != Some(url)
            || self.browser.is_some()
        {
            return;
        }
        self.browser_events = Rc::new(RefCell::new(BrowserEvents::default()));
        let title = tr(self.locale, "auth.embeddedTitle", "Entrar com a Microsoft");
        match NativeLoginBrowser::new(window, url, &title, self.browser_events.clone()) {
            Ok(browser) => self.browser = Some(browser),
            Err(error) => {
                eprintln!("[auth-browser] state=failed detail={error}");
                self.emit_intent(AuthenticationIntent::LoginBrowserFailed);
                return;
            }
        }
        self.browser_pump = Some(cx.spawn(async move |view, cx| {
            loop {
                let interval = if cfg!(target_os = "linux") { 16 } else { 100 };
                cx.background_executor()
                    .timer(Duration::from_millis(interval))
                    .await;
                let active = view.update(cx, |this, cx| {
                    let Some(browser) = &this.browser else {
                        return false;
                    };
                    browser.pump_events();
                    let (callback, closed) = {
                        let mut events = this.browser_events.borrow_mut();
                        (events.callback.take(), events.closed)
                    };
                    if let Some(callback) = callback {
                        this.received_browser_callback();
                        this.emit_intent(AuthenticationIntent::CompleteSignIn(callback));
                        cx.notify();
                        return false;
                    }
                    if closed {
                        this.shutdown_browser();
                        this.emit_intent(AuthenticationIntent::CancelSignIn);
                        return false;
                    }
                    true
                });
                if !active.unwrap_or(false) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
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
                "Não foi possível abrir a janela de autenticação Microsoft.",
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

impl AuthenticationWindow {
    fn primary_button(
        theme: Theme,
        id: &'static str,
        label: SharedString,
        enabled: bool,
    ) -> Stateful<gpui::Div> {
        let brand = theme.color_rgb("startupBrand");
        let on_brand = theme.color_rgb("startupOnBrand");
        div()
            .id(id)
            .w_full()
            .min_h(px(40.))
            .px(px(12.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(if enabled { brand } else { theme.line }))
            .bg(rgb(if enabled { brand } else { theme.surface2 }))
            .text_color(rgb(theme.color_rgb(if enabled {
                "startupOnBrand"
            } else {
                "startupMuted"
            })))
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .when(enabled, |button| {
                button
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.color_rgb("startupBrandHover"))))
                    .active(|style| style.bg(rgb(brand)).border_color(rgb(on_brand)))
                    .focus_visible(|style| style.border_2().border_color(rgb(on_brand)))
            })
            .child(label)
    }

    fn status(&self, icon: AnyElement, label: SharedString, color: u32) -> impl IntoElement {
        div()
            .w_full()
            .min_h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(rgb(color))
            .text_center()
            .child(icon)
            .child(label)
    }

    fn waiting(&self, label: SharedString) -> impl IntoElement {
        let theme = self.theme;
        let spinner = svg()
            .data(include_bytes!(
                "../../../assets/fluent/SpinnerIosRegular-muted.svg"
            ))
            .size(px(16.))
            .flex_none()
            .text_color(rgb(theme.color_rgb("startupBrandSoft")))
            .with_animation(
                "auth-spinner",
                Animation::new(Duration::from_millis(950)).repeat(),
                |icon, progress| {
                    icon.with_transformation(Transformation::rotate(gpui::Radians(
                        progress * std::f32::consts::TAU,
                    )))
                },
            );
        self.status(
            spinner.into_any_element(),
            label,
            theme.color_rgb("startupMuted"),
        )
    }
}

impl Render for AuthenticationWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.authentication");
        if !self.completed && self.auth_error_code == 0 && !self.browser_callback_received {
            if let Some(browser) = &self.browser {
                browser.resize(window);
            } else if !self.browser_init_scheduled
                && let Some(url) = self.auth_url.clone().filter(|url| !url.is_empty())
            {
                self.browser_init_scheduled = true;
                cx.on_next_frame(window, move |this, window, cx| {
                    this.create_browser(&url, window, cx)
                });
            }
        }
        #[cfg(not(target_os = "linux"))]
        if self.browser.is_some() {
            // The system WebView owns interaction while signing in. Do not
            // keep an animated GPUI login screen rendering underneath it.
            return div()
                .id("authentication-native-host")
                .size_full()
                .bg(rgb(self.theme.color_rgb("startupCanvas")));
        }
        let theme = self.theme;
        let locale = self.locale;
        let tone = if theme.is_dark { "dark" } else { "light" };
        let compact = window.viewport_size().height < px(525.);
        let login_url = self
            .auth_url
            .as_deref()
            .filter(|url| !url.is_empty())
            .map(str::to_owned);
        let error = self.auth_error_message();
        let button_tone = if theme.color_rgb("startupOnBrand") == 0 {
            "light"
        } else {
            "dark"
        };
        let card = div()
            .w_full()
            .max_w(px(368.))
            .p(px(if compact { 16. } else { 20. }))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.color_rgb("startupCanvas2")));

        let content = if self.completed {
            card.child(self.status(
                fluent_icon("CheckmarkCircleRegular", tone, 16.),
                tr(locale, "auth.connected", "Conta conectada com sucesso"),
                theme.success,
            ))
            .into_any_element()
        } else if login_url.is_some() {
            card.child(self.waiting(tr(locale, "startup.signingIn", "Aguardando autenticação…")))
                .child(
                    Self::primary_button(
                        theme,
                        "auth-open-login-window",
                        tr(locale, "auth.returnToLogin", "Continuar entrada"),
                        !self.browser_callback_received,
                    )
                    .child(fluent_icon("OpenRegular", button_tone, 16.))
                    .on_click(cx.listener(Self::open_browser)),
                )
                .into_any_element()
        } else if self.busy {
            card.child(self.waiting(tr(locale, "auth.preparing", "Preparando autenticação…")))
                .into_any_element()
        } else {
            let label = if error.is_some() {
                tr(locale, "startup.retry", "Tentar novamente")
            } else {
                tr(locale, "startup.signIn", "Continuar com a Microsoft")
            };
            let selected_kind = self.account_kind;
            let show_kind_picker = !self.reauth;
            let kind_option = |kind: AccountKind, id: &'static str, title: SharedString| {
                let active = selected_kind == kind;
                div()
                    .id(id)
                    .flex_1()
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if active {
                        theme.color_rgb("startupBrand")
                    } else {
                        theme.line
                    }))
                    .bg(if active {
                        theme.color("brandWash")
                    } else {
                        theme.color("transparent")
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active {
                        theme.color_rgb("startupInk")
                    } else {
                        theme.color_rgb("startupMuted")
                    }))
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.account_kind != kind {
                            this.account_kind = kind;
                            this.emit_intent(AuthenticationIntent::SelectAccountKind(kind));
                            cx.notify();
                        }
                    }))
            };
            card.when(show_kind_picker, |card| {
                card.child(
                    div()
                        .w_full()
                        .mb(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.color_rgb("startupMuted")))
                                .child(tr(
                                    locale,
                                    "auth.accountKindLabel",
                                    "Tipo de conta Microsoft",
                                )),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .gap(px(6.))
                                .child(kind_option(
                                    AccountKind::WorkOrSchool,
                                    "auth-kind-work",
                                    tr(locale, "accounts.kind.workOrSchool", "Trabalho ou escola"),
                                ))
                                .child(kind_option(
                                    AccountKind::Personal,
                                    "auth-kind-personal",
                                    tr(locale, "accounts.kind.personal", "Pessoal"),
                                )),
                        ),
                )
            })
            .when_some(error, |card, message| {
                card.child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(rgb(theme.color_rgb("startupDanger")))
                        .child(message),
                )
            })
            .child(
                Self::primary_button(theme, "auth-sign-in", label, true)
                    .on_click(cx.listener(Self::sign_in)),
            )
            .into_any_element()
        };

        let brand = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(if compact { 4. } else { 8. }))
            .child(
                gpui::img(asset_path("logo_st.png"))
                    .size(px(if compact { 52. } else { 56. }))
                    .object_fit(ObjectFit::Cover)
                    .rounded(px(12.)),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("SuperiorTeams"),
            );
        let title = if self.reauth {
            tr(locale, "startup.reauthTitle", "Conecte sua conta novamente")
        } else {
            tr(locale, "startup.connectTitle", "Conecte sua conta")
        };
        let description = if self.reauth {
            tr(
                locale,
                "startup.reauthBody",
                "Sua sessão precisa ser renovada para continuar.",
            )
        } else {
            tr(
                locale,
                "startup.connectBody",
                "Entre com sua conta Microsoft para abrir suas conversas e sua agenda.",
            )
        };
        let header = div()
            .w_full()
            .max_w(px(360.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .text_center()
                    .text_size(px(23.))
                    .line_height(px(30.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when(!self.completed, |header| {
                header.child(
                    div()
                        .text_center()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(rgb(theme.color_rgb("startupMuted")))
                        .child(description),
                )
            });
        let footer = div()
            .w_full()
            .max_w(px(368.))
            .pt(px(8.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(rgb(theme.color_rgb("startupMuted")))
            .child(fluent_icon("ShieldCheckmarkRegular", tone, 15.))
            .child(tr(
                locale,
                "auth.secureProvider",
                "Autenticação segura via Microsoft",
            ));

        div()
            .id("authentication-window")
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .on_key_down(|event, window, cx| {
                let key = &event.keystroke;
                let modifiers = key.modifiers;
                if key.key != "tab" || modifiers.control || modifiers.alt || modifiers.platform {
                    return;
                }
                if modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                window.prevent_default();
                cx.stop_propagation();
            })
            .size_full()
            .overflow_hidden()
            .rounded(px(APP_WINDOW_CORNER_RADIUS_POINTS))
            .bg(rgb(theme.color_rgb("startupCanvas")))
            .font(crate::ui::theme::application_ui_font())
            .text_color(rgb(theme.color_rgb("startupInk")))
            .child(
                div()
                    .id("authentication-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .px(px(20.))
                            .pt(px(32.))
                            .pb(px(if compact { 12. } else { 16. }))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(if compact { 12. } else { 16. }))
                            .child(brand)
                            .child(header)
                            .child(content)
                            .child(footer),
                    ),
            )
    }
}
