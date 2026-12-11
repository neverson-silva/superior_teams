//! Menu da conta Microsoft 365 no canto superior direito.
//!
//! Porta estrutural do componente React `components/TopBar.tsx` da versão
//! Tauri: gatilho de 28 px, painel de 316 px ancorado abaixo do avatar, linhas
//! com chevron e quatro subpáginas. Este módulo apenas apresenta o estado já
//! resolvido pelo backend; toda escrita sai por intenções.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, ImageSource, Render, SharedString, Window,
    div, img, prelude::*, px, rgb,
};

use crate::ui::{
    assets::fluent_icon,
    chat::{avatar_image_source, avatar_presence_badge},
    i18n::{Locale, tr},
    teams::TeamTextArea,
    theme::{Theme, ThemeVariant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountMenuPage {
    Home,
    Presence,
    Notifications,
    WorkLocation,
    StatusMessage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountMenuIntent {
    Close,
    Back,
    OpenPage(AccountMenuPage),
    SignOut,
    ShowAccount,
    ConnectAnotherAccount,
    SetPresence {
        availability: String,
        duration: String,
    },
    SetWorkLocation {
        location: String,
    },
    SetStatusMessage {
        message: String,
        duration: String,
    },
}

type RowAction = Rc<dyn Fn(&mut AccountMenuView, &mut Context<AccountMenuView>)>;

const PRESENCE_CHOICES: [(&str, &str, &str); 6] = [
    ("available", "top-bar.presence.available", "Available"),
    ("busy", "top-bar.presence.busy", "Busy"),
    ("doNotDisturb", "top-bar.presence.dnd", "DoNotDisturb"),
    ("beRightBack", "top-bar.presence.brb", "BeRightBack"),
    ("away", "top-bar.presence.away", "Away"),
    ("offline", "top-bar.presence.offline", "Offline"),
];

const DURATIONS: [(&str, &str, &str); 3] = [
    ("oneHour", "top-bar.oneHour", "top-bar.forOneHour"),
    ("fourHours", "top-bar.fourHours", "top-bar.forFourHours"),
    ("oneDay", "top-bar.oneDay", "top-bar.forOneDay"),
];

pub struct AccountMenuView {
    theme: Theme,
    locale: Locale,
    focus_handle: FocusHandle,
    intent_handler: Option<Rc<dyn Fn(AccountMenuIntent)>>,
    page: AccountMenuPage,
    name: String,
    email: String,
    image: Option<ImageSource>,
    presence: String,
    presence_label: String,
    status_message: String,
    work_location: Option<String>,
    authenticated: bool,
    busy: bool,
    issue: String,
    saved: bool,
    presence_duration: usize,
    status_duration: usize,
    status_field: Entity<TeamTextArea>,
    /// Posição Y (coordenadas de janela) do último clique em uma linha.
    /// Usada para ancorar o submenu à linha que o abriu, como no Teams.
    last_click_y: f32,
    /// Topo do submenu derivado da linha acionada.
    submenu_top: Option<f32>,
}

impl AccountMenuView {
    pub fn new(cx: &mut Context<Self>, theme: Theme, locale: Locale) -> Self {
        let weak = cx.entity().downgrade();
        let status_field = cx.new(|field_cx| {
            TeamTextArea::new(
                field_cx,
                theme,
                locale,
                "top-bar.statusMessagePlaceholder",
                "Compartilhe o que as pessoas precisam saber",
                "",
                280.,
                72.,
                theme.color("surface0"),
                theme.color_rgb("line"),
                move |_text, app| {
                    if let Some(view) = weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            this.saved = false;
                            cx.notify();
                        });
                    }
                },
            )
            .with_id("account-status-message")
            .with_text_metrics(12., 18.)
        });
        Self {
            theme,
            locale,
            focus_handle: cx.focus_handle(),
            intent_handler: None,
            page: AccountMenuPage::Home,
            name: String::new(),
            email: String::new(),
            image: None,
            presence: "unknown".to_owned(),
            presence_label: tr(locale, "presence.status.unknown", "Presença desconhecida")
                .to_string(),
            status_message: String::new(),
            work_location: None,
            authenticated: false,
            busy: false,
            issue: String::new(),
            saved: false,
            presence_duration: 0,
            status_duration: 1,
            status_field,
            last_click_y: 0.,
            submenu_top: None,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(AccountMenuIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(AccountMenuIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    fn emit(&self, intent: AccountMenuIntent) {
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        if self.theme == theme && self.locale == locale {
            return;
        }
        self.theme = theme;
        self.locale = locale;
        self.status_field.update(cx, |field, cx| {
            field.set_theme_locale(theme, locale, cx);
        });
        cx.notify();
    }

    pub fn set_account(
        &mut self,
        name: String,
        email: String,
        photo: &str,
        presence: String,
        presence_label: String,
        status_message: String,
        authenticated: bool,
        cx: &mut Context<Self>,
    ) {
        self.image = if authenticated {
            avatar_image_source(photo)
        } else {
            None
        };
        self.name = name;
        self.email = email;
        self.presence = presence;
        self.presence_label = presence_label;
        self.status_message = status_message;
        self.authenticated = authenticated;
        cx.notify();
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        if self.busy != busy {
            self.busy = busy;
            cx.notify();
        }
    }

    pub fn set_issue(&mut self, issue: String, cx: &mut Context<Self>) {
        if self.issue != issue {
            self.issue = issue;
            cx.notify();
        }
    }

    pub fn set_work_location(&mut self, location: Option<String>, cx: &mut Context<Self>) {
        if self.work_location != location {
            self.work_location = location;
            cx.notify();
        }
    }

    pub fn mark_saved(&mut self, cx: &mut Context<Self>) {
        self.saved = true;
        cx.notify();
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.page = AccountMenuPage::Home;
        self.submenu_top = None;
        self.issue.clear();
        self.saved = false;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.page = AccountMenuPage::Home;
        self.submenu_top = None;
        cx.notify();
    }

    pub fn page(&self) -> AccountMenuPage {
        self.page
    }

    fn menu_bg(&self) -> gpui::Rgba {
        if self.theme.is_dark {
            // Fundo do popover no tema escuro, idêntico ao Teams.
            rgb(0x292929)
        } else {
            rgb(self.theme.color_rgb("chatMenuBackground"))
        }
    }

    fn footer_bg(&self) -> gpui::Rgba {
        if self.theme.is_dark {
            // Faixa inferior "Conectar outra conta" mais escura que o painel.
            rgb(0x141414)
        } else {
            self.theme.color("surface0")
        }
    }

    fn icon_tone(&self) -> &'static str {
        if self.theme.variant == ThemeVariant::HighContrast {
            "brand"
        } else if self.theme.is_dark {
            "muted"
        } else {
            "light"
        }
    }

    fn show_page(&mut self, page: AccountMenuPage, cx: &mut Context<Self>) {
        if page == AccountMenuPage::StatusMessage {
            let draft = self.status_message.clone();
            self.status_field
                .update(cx, |field, cx| field.set_text(draft, cx));
        }
        // Ancoragem ao trigger: o topo do submenu deriva da linha clicada,
        // nunca de um offset fixo do painel.
        if page != AccountMenuPage::Home {
            self.submenu_top = Some(self.last_click_y);
        } else {
            self.submenu_top = None;
        }
        self.page = page;
    }

    fn row(
        &self,
        cx: &mut Context<Self>,
        id: impl Into<SharedString>,
        icon: AnyElement,
        label: SharedString,
        chevron: bool,
        selected: bool,
        action: RowAction,
    ) -> AnyElement {
        let theme = self.theme;
        let fill = if selected {
            theme.color("brandWash")
        } else {
            gpui::rgba(0x00000000)
        };
        let hover_fill = rgb(theme.color_rgb("surface2"));
        let id: SharedString = id.into();
        div()
            .id(id)
            .w_full()
            .min_h(px(32.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .rounded(px(6.))
            .bg(fill)
            .hover(|style| style.bg(hover_fill))
            .cursor_pointer()
            .child(div().w(px(20.)).flex_none().child(icon))
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .text_size(px(12.))
                    .child(label),
            )
            .when(chevron, |this| {
                this.child(div().w(px(16.)).flex_none().child(fluent_icon(
                    "ChevronRightRegular",
                    self.icon_tone(),
                    14.,
                )))
            })
            .on_click(cx.listener(move |view, event: &gpui::ClickEvent, _, cx| {
                // Guarda a posição do clique para ancorar o submenu à linha.
                view.last_click_y = event.position().y / px(1.);
                action(view, cx)
            }))
            .into_any_element()
    }

    /// Linha compacta usada dentro dos submenus contextuais.
    fn sub_row(
        &self,
        cx: &mut Context<Self>,
        id: impl Into<SharedString>,
        icon: AnyElement,
        label: SharedString,
        selected: bool,
        action: RowAction,
    ) -> AnyElement {
        self.row_sized(cx, id, icon, label, false, selected, 28., action)
    }

    fn row_sized(
        &self,
        cx: &mut Context<Self>,
        id: impl Into<SharedString>,
        icon: AnyElement,
        label: SharedString,
        chevron: bool,
        selected: bool,
        min_height: f32,
        action: RowAction,
    ) -> AnyElement {
        let theme = self.theme;
        let fill = if selected {
            theme.color("brandWash")
        } else {
            gpui::rgba(0x00000000)
        };
        let hover_fill = rgb(theme.color_rgb("surface2"));
        let id: SharedString = id.into();
        div()
            .id(id)
            .w_full()
            .min_h(px(min_height))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .rounded(px(4.))
            .bg(fill)
            .hover(|style| style.bg(hover_fill))
            .cursor_pointer()
            .child(div().w(px(20.)).flex_none().child(icon))
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .text_size(px(12.))
                    .child(label),
            )
            .when(chevron, |this| {
                this.child(div().w(px(16.)).flex_none().child(fluent_icon(
                    "ChevronRightRegular",
                    self.icon_tone(),
                    14.,
                )))
            })
            .on_click(cx.listener(move |view, event: &gpui::ClickEvent, _, cx| {
                // Guarda a posição do clique para ancorar o submenu à linha.
                view.last_click_y = event.position().y / px(1.);
                action(view, cx)
            }))
            .into_any_element()
    }

    /// Cabeçalho discreto do submenu contextual: voltar + título pequeno,
    /// sem a cara de painel independente.
    fn page_header(&self, cx: &mut Context<Self>, title: SharedString) -> impl IntoElement {
        let theme = self.theme;
        let tone = self.icon_tone();
        div()
            .h(px(32.))
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .child(
                div()
                    .id("account-submenu-back")
                    .size(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.color_rgb("surface2"))))
                    .child(fluent_icon("ChevronLeftRegular", tone, 16.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.emit(AccountMenuIntent::Back);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
    }

    fn duration_picker(
        &self,
        cx: &mut Context<Self>,
        id: &str,
        presence: bool,
    ) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let id = id.to_owned();
        let selected = if presence {
            self.presence_duration
        } else {
            self.status_duration
        };
        div()
            .id(SharedString::from(id.clone()))
            .w_full()
            .flex()
            .gap(px(4.))
            .px(px(6.))
            .children(DURATIONS.iter().enumerate().map(|(index, (_, key, _))| {
                let label = tr(locale, key, key);
                let active = index == selected;
                let presence = presence;
                let button_id = format!("{id}-{index}");
                div()
                    .id(button_id)
                    .h(px(24.))
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if active { theme.brand } else { theme.line }))
                    .bg(if active {
                        theme.color("brandWash")
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .text_size(px(11.))
                    .text_color(rgb(if active {
                        theme.brand_bright
                    } else {
                        theme.muted
                    }))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if presence {
                            this.presence_duration = index;
                        } else {
                            this.status_duration = index;
                        }
                        cx.notify();
                    }))
            }))
    }

    fn work_location_row(
        &self,
        cx: &mut Context<Self>,
        value: &'static str,
        icon: &'static str,
        label: SharedString,
    ) -> impl IntoElement {
        let selected = self.work_location.as_deref() == Some(value);
        let tone = self.icon_tone();
        self.sub_row(
            cx,
            format!("account-work-{value}"),
            fluent_icon(icon, tone, 15.),
            label,
            selected,
            Rc::new(move |this, cx| {
                this.emit(AccountMenuIntent::SetWorkLocation {
                    location: value.to_owned(),
                });
                cx.notify();
            }),
        )
    }

    fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let menu_surface = theme.color_rgb("chatMenuBackground");
        let title = tr(locale, "top-bar.accountTitle", "Conta Microsoft 365");
        let name = if self.name.trim().is_empty() {
            tr(locale, "top-bar.microsoftAccount", "Conta Microsoft")
        } else {
            SharedString::from(self.name.clone())
        };
        let email = if self.email.trim().is_empty() {
            tr(
                locale,
                "top-bar.identityUnavailable",
                "Identidade não carregada",
            )
        } else {
            SharedString::from(self.email.clone())
        };
        let show_account = tr(locale, "top-bar.showAccount", "Exibir conta");
        let sign_out = tr(locale, "top-bar.signOut", "Sair");
        let initials = account_initials(&self.name);
        let work_label = match self.work_location.as_deref() {
            Some("office") => tr(locale, "top-bar.inOffice", "No escritório"),
            Some("remote") => tr(locale, "top-bar.remoteWork", "Trabalho remoto"),
            _ => tr(
                locale,
                "top-bar.setWorkLocation",
                "Definir local de trabalho",
            ),
        };
        let status_label = if self.status_message.trim().is_empty() {
            tr(
                locale,
                "top-bar.setStatusMessage",
                "Definir mensagem de status",
            )
        } else {
            tr(locale, "top-bar.statusMessage", "Mensagem de status")
        };
        let connect = tr(
            locale,
            "top-bar.connectAnotherAccount",
            "Conectar outra conta",
        );
        let authenticated = self.authenticated;
        let sign_out_disabled = self.busy || !authenticated;

        div()
            .w_full()
            .child(
                div()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(12.))
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(authenticated, |this| {
                        this.child(
                            div()
                                .id("account-menu-sign-out")
                                .role(gpui::Role::Link)
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .py(px(3.))
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(theme.brand_bright))
                                .hover(|style| style.opacity(0.82))
                                .cursor_pointer()
                                .when(sign_out_disabled, |this| this.opacity(0.6))
                                .child(fluent_icon("SignOutRegular", self.icon_tone(), 13.))
                                .child(sign_out)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if sign_out_disabled {
                                        return;
                                    }
                                    this.emit(AccountMenuIntent::SignOut);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(!authenticated, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(locale, "top-bar.disconnected", "Desconectado")),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        div()
                            .relative()
                            .size(px(44.))
                            .flex_none()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(theme.color_rgb("topProfileBackground")))
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                            .child(SharedString::from(initials))
                            .when_some(self.image.clone(), |this, photo| {
                                this.child(
                                    img(photo)
                                        .absolute()
                                        .inset_0()
                                        .size_full()
                                        .rounded_full()
                                        .object_fit(gpui::ObjectFit::Cover)
                                        .with_fallback(|| div().into_any_element()),
                                )
                            })
                            .when(authenticated, |this| {
                                this.child(
                                    avatar_presence_badge(theme, &self.presence, 10., menu_surface)
                                        .absolute()
                                        .right(px(-1.))
                                        .bottom(px(-1.)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .mt(px(2.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(rgb(theme.muted))
                                            .child(email),
                                    )
                                    .child(
                                        div()
                                            .id("account-menu-show-account")
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_size(px(11.))
                                            .text_color(rgb(theme.muted))
                                            .hover(|style| style.text_color(rgb(theme.text)))
                                            .cursor_pointer()
                                            .child(show_account)
                                            .child(fluent_icon(
                                                "OpenRegular",
                                                self.icon_tone(),
                                                12.,
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.emit(AccountMenuIntent::ShowAccount);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            .when(authenticated, |this| {
                this.child(
                    div().w_full().px(px(8.)).pb(px(8.)).child(
                        self.row(
                            cx,
                            "account-menu-status",
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(avatar_presence_badge(
                                    theme,
                                    &self.presence,
                                    12.,
                                    menu_surface,
                                ))
                                .into_any_element(),
                            SharedString::from(self.presence_label.clone()),
                            true,
                            self.page == AccountMenuPage::Presence,
                            Rc::new(|this, cx| {
                                this.show_page(AccountMenuPage::Presence, cx);
                                this.emit(AccountMenuIntent::OpenPage(AccountMenuPage::Presence));
                                cx.notify();
                            }),
                        ),
                    ),
                )
            })
            .when(authenticated, |this| {
                this.child(
                    div()
                        .w_full()
                        .px(px(8.))
                        .pb(px(8.))
                        .child(self.row(
                            cx,
                            "account-menu-notifications",
                            fluent_icon("AlertRegular", self.icon_tone(), 16.),
                            tr(locale, "top-bar.pauseNotifications", "Pausar notificações"),
                            true,
                            self.page == AccountMenuPage::Notifications,
                            Rc::new(|this, cx| {
                                this.show_page(AccountMenuPage::Notifications, cx);
                                this.emit(AccountMenuIntent::OpenPage(
                                    AccountMenuPage::Notifications,
                                ));
                                cx.notify();
                            }),
                        ))
                        .child(self.row(
                            cx,
                            "account-menu-work-location",
                            fluent_icon("HomeRegular", self.icon_tone(), 16.),
                            work_label,
                            true,
                            self.page == AccountMenuPage::WorkLocation,
                            Rc::new(|this, cx| {
                                this.show_page(AccountMenuPage::WorkLocation, cx);
                                this.emit(AccountMenuIntent::OpenPage(
                                    AccountMenuPage::WorkLocation,
                                ));
                                cx.notify();
                            }),
                        ))
                        .child(self.row(
                            cx,
                            "account-menu-status-message",
                            fluent_icon("ChatRegular", self.icon_tone(), 16.),
                            status_label,
                            true,
                            self.page == AccountMenuPage::StatusMessage,
                            Rc::new(|this, cx| {
                                this.show_page(AccountMenuPage::StatusMessage, cx);
                                this.emit(AccountMenuIntent::OpenPage(
                                    AccountMenuPage::StatusMessage,
                                ));
                                cx.notify();
                            }),
                        )),
                )
            })
            .child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .bg(self.footer_bg())
                    .px(px(8.))
                    .py(px(8.))
                    .child(self.row(
                        cx,
                        "account-menu-connect",
                        fluent_icon("PersonAddRegular", self.icon_tone(), 16.),
                        connect,
                        false,
                        false,
                        Rc::new(|this, cx| {
                            this.emit(AccountMenuIntent::ConnectAnotherAccount);
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_submenu(&self, cx: &mut Context<Self>, top: f32) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let title = match self.page {
            AccountMenuPage::Presence => tr(locale, "top-bar.status", "Status"),
            AccountMenuPage::Notifications => {
                tr(locale, "top-bar.pauseNotifications", "Pausar notificações")
            }
            AccountMenuPage::WorkLocation => {
                tr(locale, "top-bar.workLocation", "Local de trabalho")
            }
            AccountMenuPage::StatusMessage => {
                tr(locale, "top-bar.statusMessage", "Mensagem de status")
            }
            AccountMenuPage::Home => SharedString::from(String::new()),
        };
        let mut presence_rows: Vec<AnyElement> = Vec::new();
        for (value, key, availability) in PRESENCE_CHOICES {
            let label = tr(locale, key, key);
            let selected = presence_key(&self.presence) == presence_key(availability);
            let value = value.to_owned();
            let duration = DURATIONS[self.presence_duration].0.to_owned();
            presence_rows.push(
                self.sub_row(
                    cx,
                    format!("account-presence-{value}"),
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(avatar_presence_badge(
                            theme,
                            availability,
                            12.,
                            theme.color_rgb("chatMenuBackground"),
                        ))
                        .into_any_element(),
                    label,
                    selected,
                    Rc::new(move |this, cx| {
                        this.emit(AccountMenuIntent::SetPresence {
                            availability: value.clone(),
                            duration: duration.clone(),
                        });
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
        }
        let mut notify_rows: Vec<AnyElement> = Vec::new();
        for (value, _, label_key) in DURATIONS {
            let label = tr(locale, label_key, label_key);
            let duration = value.to_owned();
            notify_rows.push(
                self.sub_row(
                    cx,
                    format!("account-notify-{duration}"),
                    fluent_icon("ChevronRightRegular", self.icon_tone(), 14.),
                    label,
                    false,
                    Rc::new(move |this, cx| {
                        this.emit(AccountMenuIntent::SetPresence {
                            availability: "doNotDisturb".to_owned(),
                            duration: duration.clone(),
                        });
                        cx.notify();
                    }),
                )
                .into_any_element(),
            );
        }
        div()
            .id("account-submenu-panel")
            .absolute()
            .top(px(top))
            .right(px(334.))
            .w(px(264.))
            .max_h(px(480.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(self.menu_bg())
            .text_color(rgb(theme.color_rgb("appText")))
            .shadow_lg()
            .occlude()
            .child(self.page_header(cx, title))
            .child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .when(self.page == AccountMenuPage::Presence, |this| {
                        this.child(
                            div()
                                .px(px(6.))
                                .pb(px(4.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(locale, "top-bar.changeStatus", "Alterar status")),
                        )
                        .children(presence_rows)
                        .child(
                            div()
                                .mt(px(6.))
                                .border_t_1()
                                .border_color(rgb(theme.line))
                                .pt(px(6.))
                                .child(
                                    div()
                                        .mb(px(4.))
                                        .px(px(6.))
                                        .text_size(px(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(tr(
                                            locale,
                                            "top-bar.resetStatusAfter",
                                            "Redefinir status após",
                                        )),
                                )
                                .child(self.duration_picker(cx, "account-presence-duration", true)),
                        )
                    })
                    .when(self.page == AccountMenuPage::Notifications, |this| {
                        this.child(
                            div()
                                .px(px(6.))
                                .pb(px(6.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "top-bar.notificationsPaused",
                                    "O Teams pausa alertas quando seu status fica como Não perturbe.",
                                )),
                        )
                        .children(notify_rows)
                    })
                    .when(self.page == AccountMenuPage::WorkLocation, |this| {
                        this.child(
                            div()
                                .px(px(6.))
                                .pb(px(6.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "top-bar.locationActiveToday",
                                    "Este local fica ativo até o fim do dia.",
                                )),
                        )
                        .child(self.work_location_row(
                            cx,
                            "office",
                            "BuildingRegular",
                            tr(locale, "top-bar.inOffice", "No escritório"),
                        ))
                        .child(self.work_location_row(
                            cx,
                            "remote",
                            "HomeRegular",
                            tr(locale, "top-bar.remoteWork", "Trabalho remoto"),
                        ))
                        .child(self.work_location_row(
                            cx,
                            "clear",
                            "DismissRegular",
                            tr(locale, "top-bar.clearWorkLocation", "Limpar local de trabalho"),
                        ))
                    })
                    .when(self.page == AccountMenuPage::StatusMessage, |this| {
                        this.when(!self.status_message.trim().is_empty(), |this| {
                            this.child(
                                div()
                                    .mb(px(8.))
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgb(theme.color_rgb("surface2")))
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(current_message(locale, &self.status_message)),
                            )
                        })
                        .child(
                            div()
                                .px(px(8.))
                                .pb(px(4.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "top-bar.statusMessageLabel",
                                    "Mensagem de status",
                                )),
                        )
                        .child(self.status_field.clone())
                        .child(
                            div()
                                .mt(px(8.))
                                .px(px(8.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "top-bar.clearMessageAfter",
                                    "Limpar mensagem após",
                                )),
                        )
                        .child(self.duration_picker(cx, "account-status-duration", false))
                        .child(
                            div()
                                .id("account-status-save")
                                .mt(px(8.))
                                .ml(px(8.))
                                .h(px(32.))
                                .self_end()
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .rounded(px(6.))
                                .bg(rgb(theme.brand))
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(theme.color_rgb("textOnAccent")))
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme.color_rgb("brandHover"))))
                                .when(self.busy, |this| this.opacity(0.6))
                                .child(tr(locale, "top-bar.saveMessage", "Salvar mensagem"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let message = this.status_field.read(cx).text.clone();
                                    let duration = DURATIONS[this.status_duration].0.to_owned();
                                    if message.trim().is_empty() || this.busy {
                                        return;
                                    }
                                    this.emit(AccountMenuIntent::SetStatusMessage {
                                        message,
                                        duration,
                                    });
                                    cx.notify();
                                })),
                        )
                        .when(self.saved, |this| {
                            this.child(
                                div()
                                    .mt(px(8.))
                                    .px(px(8.))
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.success))
                                    .child(tr(
                                        locale,
                                        "top-bar.messageUpdated",
                                        "Mensagem atualizada no Teams.",
                                    )),
                            )
                        })
                    })
                    .when(self.busy, |this| {
                        this.child(
                            div()
                                .mt(px(8.))
                                .px(px(8.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "top-bar.savingChange",
                                    "Salvando alteração…",
                                )),
                        )
                    })
                    .children(if self.issue.trim().is_empty() {
                        None
                    } else {
                        Some(
                            div()
                                .mt(px(8.))
                                .px(px(2.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.danger))
                                .child(self.issue.clone()),
                        )
                    }),
            )
    }
}

impl Focusable for AccountMenuView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AccountMenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let viewport_height = window.viewport_size().height / px(1.);
        // O contêiner ocupa a janela para que os painéis `absolute` tenham a
        // mesma origem de layout da raiz. Escape e clique fora são tratados
        // pelo shell raiz.
        let mut root = div()
            .id("account-menu-root")
            .absolute()
            .inset_0()
            .track_focus(&self.focus_handle);
        root = root.child(
            div()
                .id("account-menu-panel")
                .absolute()
                .top(px(44.))
                .right(px(10.))
                .w(px(316.))
                .max_h(px((viewport_height - 72.).max(240.)))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(self.menu_bg())
                .text_color(rgb(theme.color_rgb("appText")))
                .shadow_lg()
                .child(self.render_home(cx)),
        );
        if self.page != AccountMenuPage::Home {
            // Ancoragem vertical ao trigger: o topo do submenu nasce da linha
            // clicada (clique - meia linha), com contenção na janela.
            let anchor = self.submenu_top.unwrap_or(120.);
            let top = (anchor - 20.).clamp(44., (viewport_height - 280.).max(44.));
            root = root.child(self.render_submenu(cx, top));
        }
        root
    }
}

/// Normaliza `availability`/`activity` do Graph para o estado usado pelo badge
/// e pelo catálogo `presence.status.*`, com a mesma tabela da versão Tauri.
pub fn normalize_presence(availability: &str, activity: &str, out_of_office: bool) -> String {
    let state = availability.trim().to_ascii_lowercase();
    let activity = activity.trim().to_ascii_lowercase();
    if out_of_office || state == "outofoffice" || activity == "outofoffice" {
        return if matches!(activity.as_str(), "inacall" | "inconferencecall") {
            "out-of-office-in-call".to_owned()
        } else if state == "available" || activity == "available" {
            "out-of-office-available".to_owned()
        } else {
            "out-of-office".to_owned()
        };
    }
    match presence_key(&state) {
        "available" => "online".to_owned(),
        "busy" => "busy".to_owned(),
        "donotdisturb" => "dnd".to_owned(),
        "away" => {
            if activity == "berightback" || state == "berightback" {
                "be-right-back".to_owned()
            } else {
                "away".to_owned()
            }
        }
        "offline" => {
            if activity == "offwork" || state == "offwork" {
                "appear-offline".to_owned()
            } else {
                "offline".to_owned()
            }
        }
        _ => "unknown".to_owned(),
    }
}

/// Rótulo localizado para um estado normalizado de presença.
pub fn localized_presence_label(locale: Locale, state: &str) -> String {
    tr(
        locale,
        &format!("presence.status.{state}"),
        "Presença desconhecida",
    )
    .to_string()
}

fn account_initials(name: &str) -> String {
    let mut words = name.split_whitespace();
    let Some(first) = words.next() else {
        return "?".to_owned();
    };
    if let Some(last) = words.next_back() {
        first
            .chars()
            .take(1)
            .chain(last.chars().take(1))
            .collect::<String>()
            .to_uppercase()
    } else {
        first.chars().take(2).collect::<String>().to_uppercase()
    }
}

fn presence_key(value: &str) -> &'static str {
    let value = value.trim().to_ascii_lowercase().replace('_', "-");
    match value.as_str() {
        "available" | "online" => "available",
        "busy" | "in-call" | "in-meeting" | "inacall" | "inconferencecall" | "inameeting" => "busy",
        "dnd" | "donotdisturb" | "presenting" | "focusing" => "donotdisturb",
        "away" | "berightback" | "be-right-back" | "availableidle" | "available-idle"
        | "inactive" => "away",
        "offline" | "offwork" | "appear-offline" => "offline",
        _ => "unknown",
    }
}

fn current_message(locale: Locale, message: &str) -> SharedString {
    let prefix = tr(locale, "top-bar.current", "Atual:");
    SharedString::from(format!("{prefix} {message}"))
}
