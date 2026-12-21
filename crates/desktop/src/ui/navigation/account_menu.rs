//! Menu da conta Microsoft 365 no canto superior direito.
//!
//! Porta estrutural do componente React `components/TopBar.tsx` da versão
//! Tauri: gatilho de 28 px, painel de 316 px ancorado abaixo do avatar, linhas
//! com chevron e quatro subpáginas. Este módulo apenas apresenta o estado já
//! resolvido pelo backend; toda escrita sai por intenções.

use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Entity, FocusHandle, Focusable, ImageSource, Pixels, Render,
    SharedString, Window, div, img, point, prelude::*, px, rgb, size,
};

use crate::domain::account::{AccountCapabilities, AccountKind, AccountProfileRecord};
use crate::domain::teams::Organization;
use crate::ui::{
    assets::fluent_icon,
    chat::{PresenceBadgeVariant, avatar_image_source, avatar_presence_badge},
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
    ChatList,
    Organizations,
    Accounts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatListSectionSetting {
    MutedChats,
    MeetingChats,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountMenuIntent {
    Close,
    Back,
    OpenPage(AccountMenuPage),
    SignOut,
    ShowAccount,
    ConnectAnotherAccount,
    SwitchAccount {
        profile_id: String,
    },
    RemoveAccount {
        profile_id: String,
    },
    ManageAccounts,
    SwitchOrganization {
        tenant_id: String,
    },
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
        show_when_messaged: bool,
    },
    ClearStatusMessage,
    SetChatListSectionVisibility {
        section: ChatListSectionSetting,
        visible: bool,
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

const ACCOUNT_MENU_WIDTH_POINTS: f32 = 316.;
const ACCOUNT_SUBMENU_WIDTH_POINTS: f32 = 264.;
const ACCOUNT_MENU_GAP_POINTS: f32 = 8.;

#[derive(Clone, Copy)]
struct PopupLayout {
    home_left: f32,
    home_top: f32,
    home_height: f32,
    submenu_left: f32,
    submenu_top: f32,
    submenu_height: f32,
}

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
    status_show_when_messaged: bool,
    work_location: Option<String>,
    authenticated: bool,
    busy: bool,
    issue: String,
    saved: bool,
    presence_duration: usize,
    status_duration: usize,
    status_field: Entity<TeamTextArea>,
    show_muted_chats: bool,
    show_meeting_chats: bool,
    organizations: Vec<Organization>,
    active_organization_id: Option<String>,
    account_profiles: Vec<AccountProfileRecord>,
    active_profile_id: String,
    account_capabilities: AccountCapabilities,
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
            status_show_when_messaged: true,
            work_location: None,
            authenticated: false,
            busy: false,
            issue: String::new(),
            saved: false,
            presence_duration: 0,
            status_duration: 1,
            status_field,
            show_muted_chats: true,
            show_meeting_chats: true,
            organizations: Vec::new(),
            active_organization_id: crate::infrastructure::local::instance_tenant()
                .map(str::to_owned),
            account_profiles: Vec::new(),
            active_profile_id: crate::infrastructure::local::instance_profile().to_owned(),
            account_capabilities: crate::infrastructure::local::instance_account_kind()
                .capabilities(),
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

    pub fn set_organizations(
        &mut self,
        organizations: Vec<Organization>,
        active_tenant_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.organizations = organizations;
        self.active_organization_id = active_tenant_id;
        cx.notify();
    }

    pub fn set_account_profiles(
        &mut self,
        profiles: Vec<AccountProfileRecord>,
        active_profile_id: String,
        capabilities: AccountCapabilities,
        cx: &mut Context<Self>,
    ) {
        self.account_profiles = profiles;
        self.active_profile_id = active_profile_id;
        self.account_capabilities = capabilities;
        cx.notify();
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
        if self.locale != locale {
            self.presence_label = localized_presence_label(locale, &self.presence);
        }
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
        status_message: String,
        authenticated: bool,
        cx: &mut Context<Self>,
    ) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.navigation.account_menu.set_account");
        self.image = if authenticated {
            avatar_image_source(photo)
        } else {
            None
        };
        self.name = name;
        self.email = email;
        if self.status_message != status_message {
            self.status_field
                .update(cx, |field, cx| field.set_text(status_message.clone(), cx));
        }
        self.status_message = status_message;
        self.authenticated = authenticated;
        cx.notify();
    }

    pub fn set_presence(&mut self, presence: &str, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.navigation.account_menu.set_presence");
        let presence = if presence.is_empty() {
            "unknown"
        } else {
            presence
        };
        if self.presence != presence {
            presence.clone_into(&mut self.presence);
            self.presence_label = localized_presence_label(self.locale, presence);
            cx.notify();
        }
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        let _profile = crate::dev_profiling::profile_scope("ui.navigation.account_menu.set_busy");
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

    pub fn set_status_message_visibility(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.status_show_when_messaged != visible {
            self.status_show_when_messaged = visible;
            cx.notify();
        }
    }

    /// Atualiza os valores de visibilidade da ChatList controlados pela aplicação.
    pub fn set_chat_list_section_visibility(
        &mut self,
        show_muted_chats: bool,
        show_meeting_chats: bool,
        cx: &mut Context<Self>,
    ) {
        if self.show_muted_chats == show_muted_chats
            && self.show_meeting_chats == show_meeting_chats
        {
            return;
        }
        self.show_muted_chats = show_muted_chats;
        self.show_meeting_chats = show_meeting_chats;
        cx.notify();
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

    #[cfg(target_os = "linux")]
    pub(crate) fn popup_bounds(&self, window: &Window) -> Vec<Bounds<Pixels>> {
        let layout = self.popup_layout(window);
        let mut bounds = vec![Bounds::new(
            point(px(layout.home_left), px(layout.home_top)),
            size(px(ACCOUNT_MENU_WIDTH_POINTS), px(layout.home_height)),
        )];
        if self.page != AccountMenuPage::Home {
            bounds.push(Bounds::new(
                point(px(layout.submenu_left), px(layout.submenu_top)),
                size(px(ACCOUNT_SUBMENU_WIDTH_POINTS), px(layout.submenu_height)),
            ));
        }
        bounds
    }

    fn popup_layout(&self, window: &Window) -> PopupLayout {
        let viewport = window.viewport_size();
        let viewport_width = viewport.width / px(1.);
        let viewport_height = viewport.height / px(1.);
        let is_linux = cfg!(target_os = "linux");
        let rail_width = if window.bounds().size.width < px(900.) {
            56.
        } else {
            66.
        };
        let home_left = if is_linux {
            rail_width + 10.
        } else {
            viewport_width - ACCOUNT_MENU_WIDTH_POINTS - 10.
        };
        let available_home_height = (viewport_height - 72.).max(240.);
        let has_extra_rows = (self.authenticated
            && self.account_capabilities.organizations_switcher
            && self.organizations.len() > 1)
            || self.account_profiles.len() > 1;
        let home_height: f32 = (if self.authenticated {
            if has_extra_rows { 416.0_f32 } else { 372.0_f32 }
        } else if self.account_profiles.len() > 1 {
            190.0_f32
        } else {
            147.0_f32
        })
        .min(available_home_height)
        .min((viewport_height - 20.).max(120.));
        let home_top = if is_linux {
            (viewport_height - 10. - home_height).max(10.)
        } else {
            44.
        };
        let submenu_height: f32 = match self.page {
            AccountMenuPage::Home => 0.0_f32,
            AccountMenuPage::Presence => 340.0_f32,
            AccountMenuPage::Notifications => 230.0_f32,
            AccountMenuPage::WorkLocation => 200.0_f32,
            AccountMenuPage::StatusMessage => 360.0_f32,
            AccountMenuPage::ChatList => 188.0_f32,
            AccountMenuPage::Organizations => 240.0_f32,
            AccountMenuPage::Accounts => 280.0_f32,
        }
        .min((viewport_height - 20.).max(120.));
        let submenu_top = if is_linux {
            let anchor = self.submenu_top.unwrap_or(home_top + 120.);
            (anchor - 20.).clamp(10., (viewport_height - submenu_height - 10.).max(10.))
        } else {
            let anchor = self.submenu_top.unwrap_or(120.);
            (anchor - 20.).clamp(44., (viewport_height - 280.).max(44.))
        };

        let preferred_submenu_left =
            home_left + ACCOUNT_MENU_WIDTH_POINTS + ACCOUNT_MENU_GAP_POINTS;
        let submenu_left = if is_linux {
            if preferred_submenu_left + ACCOUNT_SUBMENU_WIDTH_POINTS <= viewport_width - 8. {
                preferred_submenu_left
            } else {
                let left_of_home =
                    home_left - ACCOUNT_SUBMENU_WIDTH_POINTS - ACCOUNT_MENU_GAP_POINTS;
                if left_of_home >= 8. {
                    left_of_home
                } else {
                    (home_left + ACCOUNT_MENU_WIDTH_POINTS - ACCOUNT_SUBMENU_WIDTH_POINTS).clamp(
                        8.,
                        (viewport_width - ACCOUNT_SUBMENU_WIDTH_POINTS - 8.).max(8.),
                    )
                }
            }
        } else {
            viewport_width - 334. - ACCOUNT_SUBMENU_WIDTH_POINTS
        };

        PopupLayout {
            home_left,
            home_top,
            home_height,
            submenu_left,
            submenu_top,
            submenu_height,
        }
    }

    fn menu_bg(&self) -> gpui::Rgba {
        self.theme.color("chatMenuBackground")
    }

    fn footer_bg(&self) -> gpui::Rgba {
        self.theme.color("accountMenuFooterSurface")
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

    fn toggle_chat_list_section(
        &mut self,
        section: ChatListSectionSetting,
        cx: &mut Context<Self>,
    ) {
        let visible = match section {
            ChatListSectionSetting::MutedChats => {
                self.show_muted_chats = !self.show_muted_chats;
                self.show_muted_chats
            }
            ChatListSectionSetting::MeetingChats => {
                self.show_meeting_chats = !self.show_meeting_chats;
                self.show_meeting_chats
            }
        };
        self.emit(AccountMenuIntent::SetChatListSectionVisibility { section, visible });
        cx.notify();
    }

    fn chat_list_section_switch(
        &self,
        cx: &mut Context<Self>,
        section: ChatListSectionSetting,
    ) -> AnyElement {
        let theme = self.theme;
        let (enabled, label) = match section {
            ChatListSectionSetting::MutedChats => (
                self.show_muted_chats,
                tr(
                    self.locale,
                    "top-bar.showMutedChatsSection",
                    "Mostrar seção Chats silenciados",
                ),
            ),
            ChatListSectionSetting::MeetingChats => (
                self.show_meeting_chats,
                tr(
                    self.locale,
                    "top-bar.showMeetingChatsSection",
                    "Mostrar seção Chats de reunião",
                ),
            ),
        };
        let accessibility_label = label.clone();
        div()
            .id(match section {
                ChatListSectionSetting::MutedChats => "account-chat-list-muted-switch",
                ChatListSectionSetting::MeetingChats => "account-chat-list-meetings-switch",
            })
            .role(gpui::Role::Switch)
            .aria_label(accessibility_label)
            .aria_toggled(if enabled {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(true)
            .w_full()
            .min_h(px(48.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(8.))
            .rounded(px(6.))
            .hover(|style| style.bg(theme.color("surface2")))
            .cursor_pointer()
            .focus_visible(|style| {
                style
                    .border_1()
                    .border_color(rgb(theme.color_rgb("brandBright")))
            })
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(rgb(theme.color_rgb("appText")))
                    .child(label),
            )
            .child(
                div()
                    .w(px(42.))
                    .h(px(24.))
                    .flex_none()
                    .relative()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if enabled { theme.brand } else { theme.line }))
                    .bg(if enabled {
                        rgb(theme.brand)
                    } else {
                        theme.color("surface2")
                    })
                    .child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .left(px(if enabled { 21. } else { 3. }))
                            .size(px(16.))
                            .rounded_full()
                            .bg(theme.color("appRailMaterial")),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_chat_list_section(section, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "return" | "space") {
                    this.toggle_chat_list_section(section, cx);
                }
            }))
            .into_any_element()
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
            theme.color("transparent")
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
                view.last_click_y = event.position().y / px(1.);
                action(view, cx);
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
            theme.color("transparent")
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
            .when(!self.busy, |this| {
                this.hover(|style| style.bg(hover_fill)).cursor_pointer()
            })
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
                if !view.busy {
                    view.last_click_y = event.position().y / px(1.);
                    action(view, cx);
                }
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
                        theme.color("transparent")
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
        let chat_list_settings_label = tr(
            locale,
            "top-bar.chatListSettings",
            "Configurações da lista de chats",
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
                                    avatar_presence_badge(
                                        theme,
                                        &self.presence,
                                        PresenceBadgeVariant::AccountMenuAvatar,
                                        menu_surface,
                                    )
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
            .when(
                authenticated && self.account_capabilities.enterprise_presence,
                |this| {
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
                                        PresenceBadgeVariant::AccountMenuStatus,
                                        menu_surface,
                                    ))
                                    .into_any_element(),
                                SharedString::from(self.presence_label.clone()),
                                true,
                                self.page == AccountMenuPage::Presence,
                                Rc::new(|this, cx| {
                                    this.show_page(AccountMenuPage::Presence, cx);
                                    this.emit(AccountMenuIntent::OpenPage(
                                        AccountMenuPage::Presence,
                                    ));
                                    cx.notify();
                                }),
                            ),
                        ),
                    )
                },
            )
            .when(
                authenticated && self.account_capabilities.enterprise_presence,
                |this| {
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
                            .when(self.account_capabilities.work_location, |column| {
                                column.child(self.row(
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
                            })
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
                },
            )
            .when(authenticated, |this| {
                this.child(div().w_full().px(px(8.)).pb(px(8.)).child(self.row(
                    cx,
                    "account-menu-chat-list-settings",
                    fluent_icon("Settings24Regular", self.icon_tone(), 16.),
                    chat_list_settings_label,
                    true,
                    self.page == AccountMenuPage::ChatList,
                    Rc::new(|this, cx| {
                        this.show_page(AccountMenuPage::ChatList, cx);
                        this.emit(AccountMenuIntent::OpenPage(AccountMenuPage::ChatList));
                        cx.notify();
                    }),
                )))
            })
            .when(
                authenticated
                    && self.account_capabilities.organizations_switcher
                    && self.organizations.len() > 1,
                |this| {
                    this.child(div().w_full().px(px(8.)).pb(px(8.)).child(self.row(
                        cx,
                        "account-menu-organizations",
                        fluent_icon("BuildingRegular", self.icon_tone(), 16.),
                        tr(locale, "top-bar.organizations", "Organizações"),
                        true,
                        self.page == AccountMenuPage::Organizations,
                        Rc::new(|this, cx| {
                            this.show_page(AccountMenuPage::Organizations, cx);
                            this.emit(AccountMenuIntent::OpenPage(AccountMenuPage::Organizations));
                            cx.notify();
                        }),
                    )))
                },
            )
            .when(self.account_profiles.len() > 1, |this| {
                this.child(div().w_full().px(px(8.)).pb(px(8.)).child(self.row(
                    cx,
                    "account-menu-accounts",
                    fluent_icon("PeopleRegular", self.icon_tone(), 16.),
                    tr(locale, "top-bar.accounts", "Contas conectadas"),
                    true,
                    self.page == AccountMenuPage::Accounts,
                    Rc::new(|this, cx| {
                        this.show_page(AccountMenuPage::Accounts, cx);
                        this.emit(AccountMenuIntent::OpenPage(AccountMenuPage::Accounts));
                        cx.notify();
                    }),
                )))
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

    fn render_submenu(&self, cx: &mut Context<Self>, top: f32, left: f32) -> impl IntoElement {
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
            AccountMenuPage::ChatList => tr(locale, "top-bar.chatListSettings", "Lista de chats"),
            AccountMenuPage::Organizations => tr(locale, "top-bar.organizations", "Organizações"),
            AccountMenuPage::Accounts => tr(locale, "top-bar.accounts", "Contas conectadas"),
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
                            PresenceBadgeVariant::AccountMenuStatus,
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
        let muted_chats_switch =
            self.chat_list_section_switch(cx, ChatListSectionSetting::MutedChats);
        let meeting_chats_switch =
            self.chat_list_section_switch(cx, ChatListSectionSetting::MeetingChats);
        let organization_rows = self
            .organizations
            .iter()
            .map(|organization| {
                let is_active = self
                    .active_organization_id
                    .as_deref()
                    .map_or(!organization.guest, |active| active == organization.id);
                let tenant_id = organization.id.clone();
                let label = if organization.guest {
                    format!("{} · Convidado", organization.name)
                } else {
                    organization.name.clone()
                };
                self.sub_row(
                    cx,
                    format!("account-organization-{}", organization.id),
                    fluent_icon("BuildingRegular", self.icon_tone(), 16.),
                    SharedString::from(label),
                    is_active,
                    Rc::new(move |this, cx| {
                        if !is_active {
                            this.emit(AccountMenuIntent::SwitchOrganization {
                                tenant_id: tenant_id.clone(),
                            });
                        }
                        cx.notify();
                    }),
                )
            })
            .collect::<Vec<_>>();
        let account_rows = self
            .account_profiles
            .iter()
            .map(|profile| {
                let is_active = profile.profile_id == self.active_profile_id;
                let profile_id = profile.profile_id.clone();
                let switch_id = profile_id.clone();
                let remove_id = profile_id.clone();
                let primary = profile
                    .primary_label()
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if profile.pending_login {
                            tr(
                                locale,
                                "settings.accounts.pendingLogin",
                                "Aguardando login…",
                            )
                            .to_string()
                        } else {
                            tr(locale, "top-bar.microsoftAccount", "Conta Microsoft").to_string()
                        }
                    });
                let kind_suffix = match profile.account_kind {
                    AccountKind::WorkOrSchool => {
                        tr(locale, "accounts.kind.workOrSchoolShort", "Trabalho/Escola")
                    }
                    AccountKind::Personal => tr(locale, "accounts.kind.personal", "Pessoal"),
                };
                let subtitle = profile
                    .secondary_label()
                    .map(|email| format!("{email} · {kind_suffix}"))
                    .unwrap_or_else(|| kind_suffix.to_string());
                let fill = if is_active {
                    theme.color("brandWash")
                } else {
                    theme.color("transparent")
                };
                let hover_fill = rgb(theme.color_rgb("surface2"));
                div()
                    .id(SharedString::from(format!(
                        "account-menu-profile-{profile_id}"
                    )))
                    .w_full()
                    .min_h(px(40.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .bg(fill)
                    .hover(|style| style.bg(hover_fill))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "account-menu-switch-{switch_id}"
                            )))
                            .min_w(px(0.))
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .child(div().w(px(18.)).flex_none().child(fluent_icon(
                                if is_active {
                                    "CheckmarkCircleRegular"
                                } else {
                                    "PersonRegular"
                                },
                                self.icon_tone(),
                                15.,
                            )))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .font_weight(if is_active {
                                                gpui::FontWeight::SEMIBOLD
                                            } else {
                                                gpui::FontWeight::NORMAL
                                            })
                                            .child(SharedString::from(primary)),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.))
                                            .text_color(rgb(theme.muted))
                                            .child(SharedString::from(subtitle)),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_active {
                                    this.emit(AccountMenuIntent::SwitchAccount {
                                        profile_id: switch_id.clone(),
                                    });
                                }
                                cx.notify();
                            })),
                    )
                    .when(!is_active, |row| {
                        row.child(
                            div()
                                .id(SharedString::from(format!(
                                    "account-menu-remove-{remove_id}"
                                )))
                                .size(px(24.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                                .child(fluent_icon("DeleteRegular", self.icon_tone(), 13.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.emit(AccountMenuIntent::RemoveAccount {
                                        profile_id: remove_id.clone(),
                                    });
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        div()
            .id("account-submenu-panel")
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(ACCOUNT_SUBMENU_WIDTH_POINTS))
            .max_h(px(480.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(self.menu_bg())
            .text_color(rgb(theme.color_rgb("appText")))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .occlude()
            .child(self.page_header(cx, title))
            .child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .when(self.busy, |this| {
                        this.child(
                            div()
                                .px(px(6.))
                                .pb(px(6.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(locale, "top-bar.savingChange", "Salvando alteração…")),
                        )
                    })
                    .when(!self.issue.is_empty(), |this| {
                        this.child(
                            div()
                                .px(px(6.))
                                .pb(px(6.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.danger))
                                .child(self.issue.clone()),
                        )
                    })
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
                                .id("account-status-show-when-messaged")
                                .mt(px(8.))
                                .mx(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .cursor_pointer()
                                .child(fluent_icon(
                                    if self.status_show_when_messaged { "CheckboxCheckedRegular" } else { "CheckboxUncheckedRegular" },
                                    self.icon_tone(),
                                    16.,
                                ))
                                .child(tr(
                                    locale,
                                    "top-bar.showWhenPeopleMessageMe",
                                    "Mostrar quando as pessoas me enviarem mensagem",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.status_show_when_messaged = !this.status_show_when_messaged;
                                    cx.notify();
                                })),
                        )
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
                                    if this.busy {
                                        return;
                                    }
                                    this.emit(AccountMenuIntent::SetStatusMessage {
                                        message,
                                        duration,
                                        show_when_messaged: this.status_show_when_messaged,
                                    });
                                    cx.notify();
                                })),
                        )
                        .when(!self.status_message.trim().is_empty(), |this| {
                            this.child(
                                div()
                                    .id("account-status-clear")
                                    .mt(px(6.))
                                    .ml(px(8.))
                                    .h(px(28.))
                                    .self_end()
                                    .px(px(10.))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.danger))
                                    .cursor_pointer()
                                    .child(tr(locale, "top-bar.clearStatusMessage", "Limpar mensagem"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.busy {
                                            this.emit(AccountMenuIntent::ClearStatusMessage);
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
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
                    .when(self.page == AccountMenuPage::ChatList, |this| {
                        this.child(
                            div()
                                .px(px(8.))
                                .pb(px(8.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "top-bar.chatListSectionsDescription",
                                    "Escolha quais seções aparecem na lista de chats.",
                                )),
                        )
                        .child(muted_chats_switch)
                        .child(meeting_chats_switch)
                    })
                    .when(self.page == AccountMenuPage::Organizations, |this| {
                        this.children(organization_rows)
                    })
                    .when(self.page == AccountMenuPage::Accounts, |this| {
                        this.children(account_rows).child(
                            div()
                                .mt(px(6.))
                                .pt(px(6.))
                                .border_t_1()
                                .border_color(rgb(theme.line))
                                .child(self.sub_row(
                                    cx,
                                    "account-menu-manage-accounts",
                                    fluent_icon("Settings24Regular", self.icon_tone(), 15.),
                                    tr(locale, "top-bar.manageAccounts", "Gerenciar contas"),
                                    false,
                                    Rc::new(|this, cx| {
                                        this.emit(AccountMenuIntent::ManageAccounts);
                                        cx.notify();
                                    }),
                                )),
                        )
                    })
                    .when(
                        self.page == AccountMenuPage::Organizations
                            && self.organizations.is_empty(),
                        |this| {
                            this.child(
                                div()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(
                                        self.locale,
                                        "top-bar.noOrganizations",
                                        "Nenhuma organização disponível para esta conta.",
                                    )),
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
        let _profile = crate::dev_profiling::profile_scope("ui.account_menu");
        let theme = self.theme;
        let viewport_height = window.viewport_size().height / px(1.);
        let layout = self.popup_layout(window);
        // O contêiner ocupa a janela para que os painéis `absolute` tenham a
        // mesma origem de layout da raiz. Escape e clique fora são tratados
        // pelo shell raiz.
        let mut root = div()
            .id("account-menu-root")
            .absolute()
            .inset_0()
            .track_focus(&self.focus_handle);
        let mut home_panel = div()
            .id("account-menu-panel")
            .absolute()
            .w(px(ACCOUNT_MENU_WIDTH_POINTS))
            .max_h(px((viewport_height - 72.).max(240.)))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(self.menu_bg())
            .text_color(rgb(theme.color_rgb("appText")))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(self.render_home(cx));
        if cfg!(target_os = "linux") {
            home_panel = home_panel
                .left(px(layout.home_left))
                .bottom(px(10.))
                .h(px(layout.home_height));
        } else {
            home_panel = home_panel.top(px(44.)).right(px(10.));
        }
        root = root.child(home_panel);
        if self.page != AccountMenuPage::Home {
            root = root.child(self.render_submenu(cx, layout.submenu_top, layout.submenu_left));
        }
        root
    }
}

/// Rótulo localizado para um estado normalizado de presença.
fn localized_presence_label(locale: Locale, state: &str) -> String {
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
        "berightback" | "be-right-back" => "berightback",
        "away" | "availableidle" | "available-idle" | "inactive" => "away",
        "offline" | "offwork" | "appear-offline" => "offline",
        _ => "unknown",
    }
}

fn current_message(locale: Locale, message: &str) -> SharedString {
    let prefix = tr(locale, "top-bar.current", "Atual:");
    SharedString::from(format!("{prefix} {message}"))
}
