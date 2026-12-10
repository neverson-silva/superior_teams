use gpui::{
    Context, FocusHandle, KeyDownEvent, MouseButton, Render, Window, div, prelude::*, px, rgb,
};
use std::rc::Rc;

use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsIntent {
    LocaleSelected(String),
    ThemeSelected(String),
    ChatPreviewsSelected(bool),
    VerifySession,
    ConnectAccount,
}

pub struct SettingsPageView {
    pub theme: Theme,
    pub locale: Locale,
    pub locale_code: String,
    pub theme_choice: String,
    pub show_chat_previews: bool,
    pub feedback: String,
    pub account_name: String,
    pub account_email: String,
    pub session_status: String,
    pub mock_action_description: String,
    pub last_intent: Option<SettingsIntent>,
    intent_handler: Option<Rc<dyn Fn(SettingsIntent)>>,
    locale_menu_open: bool,
    theme_menu_open: bool,
    locale_menu_index: usize,
    theme_menu_index: usize,
    locale_focus: Option<FocusHandle>,
    theme_focus: Option<FocusHandle>,
    preview_focus: Option<FocusHandle>,
}

impl SettingsPageView {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            locale_code: match locale {
                Locale::System => "Sistema",
                Locale::PtBr => "pt-BR",
                Locale::Es => "es",
                Locale::EnUs => "en-US",
                Locale::Fr => "fr",
            }
            .to_owned(),
            theme_choice: "system".to_owned(),
            show_chat_previews: true,
            feedback: String::new(),
            account_name: String::new(),
            account_email: String::new(),
            session_status: String::new(),
            mock_action_description: tr(
                locale,
                "settings.mockedActionNotice",
                "Esta ação é uma simulação local. Nenhuma janela externa, serviço ou integração foi acessada.",
            )
            .to_string(),
            last_intent: None,
            intent_handler: None,
            locale_menu_open: false,
            theme_menu_open: false,
            locale_menu_index: 0,
            theme_menu_index: 0,
            locale_focus: None,
            theme_focus: None,
            preview_focus: None,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(SettingsIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(SettingsIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_preferences(
        &mut self,
        locale_code: String,
        theme_choice: String,
        previews: bool,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale_for_code(&locale_code);
        self.locale_code = locale_code;
        self.theme_choice = theme_choice;
        self.show_chat_previews = previews;
        cx.notify();
    }

    /// Synchronize the persisted chat-preview preference from the shell.
    /// This setter intentionally does not emit an intent, so shell updates do
    /// not echo back as another user change.
    pub fn set_chat_previews_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.show_chat_previews = enabled;
        cx.notify();
    }

    pub fn chat_previews_enabled(&self) -> bool {
        self.show_chat_previews
    }

    pub fn set_mock_action_description(&mut self, description: String, cx: &mut Context<Self>) {
        self.mock_action_description = description;
        cx.notify();
    }

    pub fn set_feedback(&mut self, feedback: String, cx: &mut Context<Self>) {
        self.feedback = feedback;
        cx.notify();
    }

    pub fn set_account_state(
        &mut self,
        name: String,
        email: String,
        status: String,
        feedback: String,
        cx: &mut Context<Self>,
    ) {
        self.account_name = name;
        self.account_email = email;
        self.session_status = status;
        self.feedback = feedback;
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<SettingsIntent> {
        self.last_intent.take()
    }

    fn emit_intent(&mut self, intent: SettingsIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn toggle_locale_menu(
        &mut self,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.is_keyboard() && self.locale_menu_open {
            let value = ["Sistema", "pt-BR", "es", "en-US", "fr"][self.locale_menu_index];
            self.choose_locale(value, event, window, cx);
            return;
        }
        self.locale_menu_open = !self.locale_menu_open;
        self.theme_menu_open = false;
        self.locale_menu_index = self.locale_index();
        if let Some(focus) = &self.locale_focus {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    fn toggle_theme_menu(
        &mut self,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.is_keyboard() && self.theme_menu_open {
            let value =
                ["dark", "light", "classic", "highContrast", "system"][self.theme_menu_index];
            self.choose_theme(value, event, window, cx);
            return;
        }
        self.theme_menu_open = !self.theme_menu_open;
        self.locale_menu_open = false;
        self.theme_menu_index = self.theme_index();
        if let Some(focus) = &self.theme_focus {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    fn close_menus_outside(
        &mut self,
        _: &gpui::MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locale_menu_open || self.theme_menu_open {
            self.locale_menu_open = false;
            self.theme_menu_open = false;
            cx.notify();
        }
    }

    fn locale_index(&self) -> usize {
        ["Sistema", "pt-BR", "es", "en-US", "fr"]
            .iter()
            .position(|value| *value == self.locale_code)
            .unwrap_or(0)
    }

    fn theme_index(&self) -> usize {
        ["dark", "light", "classic", "highContrast", "system"]
            .iter()
            .position(|value| *value == self.theme_choice)
            .unwrap_or(4)
    }

    fn on_locale_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.locale_menu_open = false;
            }
            "arrowdown" | "arrowup" => {
                if !self.locale_menu_open {
                    self.locale_menu_index = self.locale_index();
                }
                self.locale_menu_open = true;
                self.theme_menu_open = false;
                self.locale_menu_index = if key == "arrowdown" {
                    (self.locale_menu_index + 1) % 5
                } else {
                    (self.locale_menu_index + 4) % 5
                };
            }
            _ => return,
        }
        if let Some(focus) = &self.locale_focus {
            window.focus(focus, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_theme_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.theme_menu_open = false;
            }
            "arrowdown" | "arrowup" => {
                if !self.theme_menu_open {
                    self.theme_menu_index = self.theme_index();
                }
                self.theme_menu_open = true;
                self.locale_menu_open = false;
                self.theme_menu_index = if key == "arrowdown" {
                    (self.theme_menu_index + 1) % 5
                } else {
                    (self.theme_menu_index + 4) % 5
                };
            }
            _ => return,
        }
        if let Some(focus) = &self.theme_focus {
            window.focus(focus, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn choose_locale(
        &mut self,
        value: &'static str,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale_for_code(value);
        self.locale_code = value.to_owned();
        self.locale_menu_index = self.locale_index();
        self.locale_menu_open = false;
        self.emit_intent(SettingsIntent::LocaleSelected(value.to_owned()));
        cx.notify();
    }

    fn choose_theme(
        &mut self,
        value: &'static str,
        _: &gpui::ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_choice = value.to_owned();
        self.theme_menu_index = self.theme_index();
        self.theme_menu_open = false;
        self.emit_intent(SettingsIntent::ThemeSelected(value.to_owned()));
        cx.notify();
    }

    fn toggle_previews(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.show_chat_previews = !self.show_chat_previews;
        self.emit_intent(SettingsIntent::ChatPreviewsSelected(
            self.show_chat_previews,
        ));
        cx.notify();
    }

    fn verify_session(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.emit_intent(SettingsIntent::VerifySession);
        cx.notify();
    }

    fn connect_account(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.emit_intent(SettingsIntent::ConnectAccount);
        cx.notify();
    }

    fn locale_label(&self) -> gpui::SharedString {
        match self.locale_code.as_str() {
            "pt-BR" => tr(self.locale, "settings.ptBR", "Português (Brasil)"),
            "es" => tr(self.locale, "settings.spanish", "Español"),
            "en-US" => tr(self.locale, "settings.english", "English (United States)"),
            "fr" => tr(self.locale, "settings.french", "Français"),
            _ => tr(
                self.locale,
                "settings.systemLanguage",
                "Automático (sistema)",
            ),
        }
    }

    fn theme_label(&self) -> gpui::SharedString {
        match self.theme_choice.as_str() {
            "dark" => tr(self.locale, "settings.themeDark", "Escuro"),
            "light" => tr(self.locale, "settings.themeLight", "Claro"),
            "classic" => tr(self.locale, "settings.themeClassic", "Clássico"),
            "highContrast" => tr(self.locale, "settings.themeHighContrast", "Alto contraste"),
            _ => tr(self.locale, "settings.themeSystem", "Automático (sistema)"),
        }
    }

    fn locale_option(&self, value: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.locale_code == value;
        let active = ["Sistema", "pt-BR", "es", "en-US", "fr"]
            .iter()
            .position(|option| *option == value)
            .is_some_and(|index| index == self.locale_menu_index);
        let theme = self.theme;
        let label = match value {
            "pt-BR" => tr(self.locale, "settings.ptBR", "Português (Brasil)"),
            "es" => tr(self.locale, "settings.spanish", "Español"),
            "en-US" => tr(self.locale, "settings.english", "English (United States)"),
            "fr" => tr(self.locale, "settings.french", "Français"),
            _ => tr(
                self.locale,
                "settings.systemLanguage",
                "Automático (sistema)",
            ),
        };
        div()
            .id(value)
            .w_full()
            .px(px(9.))
            .py(px(7.))
            .rounded(px(5.))
            .bg(rgb(if selected {
                theme.surface2
            } else {
                theme.color_rgb("chatList")
            }))
            .when(active, |option| option.bg(rgb(theme.surface2)))
            .hover(|style| style.bg(rgb(theme.surface2)))
            .text_size(px(10.))
            .text_color(rgb(theme.color_rgb("appText")))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                this.choose_locale(value, event, window, cx)
            }))
            .child(label)
    }

    fn theme_option(&self, value: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.theme_choice == value;
        let active = ["dark", "light", "classic", "highContrast", "system"]
            .iter()
            .position(|option| *option == value)
            .is_some_and(|index| index == self.theme_menu_index);
        let theme = self.theme;
        let label = match value {
            "dark" => tr(self.locale, "settings.themeDark", "Escuro"),
            "light" => tr(self.locale, "settings.themeLight", "Claro"),
            "classic" => tr(self.locale, "settings.themeClassic", "Clássico"),
            "highContrast" => tr(self.locale, "settings.themeHighContrast", "Alto contraste"),
            _ => tr(self.locale, "settings.themeSystem", "Automático (sistema)"),
        };
        div()
            .id(value)
            .w_full()
            .px(px(9.))
            .py(px(7.))
            .rounded(px(5.))
            .bg(rgb(if selected {
                theme.surface2
            } else {
                theme.color_rgb("chatList")
            }))
            .when(active, |option| option.bg(rgb(theme.surface2)))
            .hover(|style| style.bg(rgb(theme.surface2)))
            .text_size(px(10.))
            .text_color(rgb(theme.color_rgb("appText")))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event, window, cx| {
                cx.stop_propagation();
                this.choose_theme(value, event, window, cx)
            }))
            .child(label)
    }
}

fn locale_for_code(value: &str) -> Locale {
    match value {
        "pt-BR" => Locale::PtBr,
        "es" => Locale::Es,
        "en-US" => Locale::EnUs,
        "fr" => Locale::Fr,
        _ => Locale::System,
    }
}

impl Render for SettingsPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale_focus = self
            .locale_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let theme_focus = self
            .theme_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let preview_focus = self
            .preview_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let theme = self.theme;
        let locale_label = self.locale_label();
        let theme_label = self.theme_label();
        let title = tr(self.locale, "settings.settings", "Configurações");
        let subtitle = tr(
            self.locale,
            "settings.subtitle",
            "Conta e preferências do SuperiorTeams",
        );
        // SettingsPage.qml currently presents the fixed local demo identity,
        // regardless of the authenticated account shown in the profile UI.
        let account_name = "Neverson Bento";
        let account_email = "neverson@example.test";
        let session_status = tr(self.locale, "settings.disconnected", "Desconectado");
        div()
            .size_full()
            .id("settings-page")
            .overflow_y_scroll()
            .bg(rgb(theme.color_rgb("appBg")))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menus_outside))
            .child(
                div()
                    .w_full()
                    .max_w(px(948.))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_size(px(21.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.color_rgb("appText"))).child(title))
                            .child(div().text_size(px(11.)).text_color(rgb(theme.muted)).child(subtitle)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(94.))
                            .flex()
                            .items_center()
                            .gap(px(15.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.color_rgb("chatList")))
                            .p(px(16.))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.color_rgb("appText"))).child(tr(self.locale, "settings.language", "Idioma")))
                                    .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(tr(self.locale, "settings.languageHelp", "Escolha o idioma da interface. A opção automática acompanha o idioma do sistema."))),
                            )
                            .child(
                                div()
                                    .id("locale-selector")
                                    .relative()
                                    .w(px(205.))
                                    .min_h(px(34.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .bg(rgb(theme.surface2))
                                    .px(px(10.))
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.color_rgb("appText")))
                                    .cursor_pointer()
                                    .track_focus(&locale_focus)
                                    .focusable()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(Self::toggle_locale_menu))
                                    .on_key_down(cx.listener(Self::on_locale_key_down))
                                    .child(locale_label)
                                    .child("⌄")
                                    .when(self.locale_menu_open, |selector| {
                                        selector.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .top(px(36.))
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.))
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(theme.line))
                                                .bg(rgb(theme.color_rgb("chatList")))
                                                .p(px(6.))
                                                // Keep presses inside the open popup from
                                                // reaching the settings-page click-away handler.
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .child(self.locale_option("Sistema", cx))
                                                .child(self.locale_option("pt-BR", cx))
                                                .child(self.locale_option("es", cx))
                                                .child(self.locale_option("en-US", cx))
                                                .child(self.locale_option("fr", cx)),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(205.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.color_rgb("chatList")))
                            .p(px(16.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(fluent_icon("ShieldCheckmarkRegular", "brand", 20.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.color_rgb("appText"))).child(tr(self.locale, "settings.account", "Conta e conexão")))
                                            .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(self.mock_action_description.clone())),
                                    ),
                            )
                            .child(div().w_full().h(px(1.)).bg(rgb(theme.line)))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap(px(20.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(div().text_size(px(9.)).text_color(rgb(theme.muted)).child(tr(self.locale, "settings.sessionState", "Estado da sessão")))
                                            .child(div().text_size(px(11.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.muted)).child(session_status)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(div().text_size(px(9.)).text_color(rgb(theme.muted)).child(tr(self.locale, "settings.microsoftAccount", "Conta Microsoft")))
                                            .child(div().text_size(px(10.)).text_color(rgb(theme.color_rgb("appText"))).truncate().child(format!("{account_name} · {account_email}"))),
                                    ),
                            )
                            .when(!self.feedback.is_empty(), |this| {
                                this.child(div().text_size(px(9.)).text_color(rgb(theme.muted)).child(self.feedback.clone()))
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap(px(7.))
                                    .child(
                                        div()
                                            .id("verify-session")
                                            .px(px(10.))
                                            .py(px(7.))
                                            .rounded(px(7.))
                                            .bg(rgb(theme.surface2))
                                            .text_size(px(10.))
                                            .text_color(rgb(theme.text))
                                            .cursor_pointer()
                                            .on_click(cx.listener(Self::verify_session))
                                            .child(tr(self.locale, "settings.verify", "Verificar sessão")),
                                    )
                                    .child(
                                        div()
                                            .id("connect-account")
                                            .px(px(10.))
                                            .py(px(7.))
                                            .rounded(px(7.))
                                            .bg(rgb(theme.brand))
                                            .text_size(px(10.))
                                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                                            .cursor_pointer()
                                            .on_click(cx.listener(Self::connect_account))
                                            .child(tr(self.locale, "settings.signInAgain", "Entrar novamente")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(94.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.color_rgb("chatList")))
                            .p(px(16.))
                            .child(fluent_icon("DesktopToolboxRegular", "brand", 20.0))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.color_rgb("appText"))).child(tr(self.locale, "settings.appearance", "Aparência")))
                                    .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(tr(self.locale, "settings.appearanceHelp", "Escolha o tema da interface."))),
                            )
                            .child(
                                div()
                                    .id("theme-selector")
                                    .relative()
                                    .w(px(180.))
                                    .min_h(px(34.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .bg(rgb(theme.surface2))
                                    .px(px(10.))
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.color_rgb("appText")))
                                    .cursor_pointer()
                                    .track_focus(&theme_focus)
                                    .focusable()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(Self::toggle_theme_menu))
                                    .on_key_down(cx.listener(Self::on_theme_key_down))
                                    .child(theme_label)
                                    .child("⌄")
                                    .when(self.theme_menu_open, |selector| {
                                        selector.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .top(px(36.))
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.))
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(theme.line))
                                                .bg(rgb(theme.color_rgb("chatList")))
                                                .p(px(6.))
                                                // Keep presses inside the open popup from
                                                // reaching the settings-page click-away handler.
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .child(self.theme_option("dark", cx))
                                                .child(self.theme_option("light", cx))
                                                .child(self.theme_option("classic", cx))
                                                .child(self.theme_option("highContrast", cx))
                                                .child(self.theme_option("system", cx)),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(100.))
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.color_rgb("chatList")))
                            .p(px(16.))
                            .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.color_rgb("appText"))).child(tr(self.locale, "settings.chatMessages", "Chat e mensagens")))
                            .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(tr(self.locale, "settings.chatHelp", "Escolha se a lista de conversas deve exibir o conteúdo da mensagem mais recente.")))
                            .child(
                                div()
                                    .w_full()
                                    .mt(px(3.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(div().text_size(px(10.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.color_rgb("appText"))).child(tr(self.locale, "settings.showPreviews", "Mostrar prévia das mensagens")))
                                            .child(div().text_size(px(9.)).text_color(rgb(theme.muted)).child(tr(self.locale, "settings.showPreviewsHelp", "Controla o conteúdo mostrado nas conversas e seções."))),
                                    )
                                    .child(
                                        div()
                                            .id("chat-previews-switch")
                                            .w(px(38.))
                                            .h(px(22.))
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_start()
                                            .when(self.show_chat_previews, |this| this.justify_end())
                                            .bg(rgb(if self.show_chat_previews { theme.brand } else { theme.muted2 }))
                                            .p(px(3.))
                                            .cursor_pointer()
                                            .track_focus(&preview_focus)
                                            .focusable()
                                            .on_click(cx.listener(Self::toggle_previews))
                                            .child(div().size(px(16.)).rounded_full().bg(rgb(theme.color_rgb("appBg")))),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(94.))
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.color_rgb("chatList")))
                            .p(px(16.))
                            .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(theme.color_rgb("appText"))).child(tr(self.locale, "settings.dataPrivacy", "Dados e privacidade")))
                            .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(self.mock_action_description.clone())),
                    ),
            )
    }
}
