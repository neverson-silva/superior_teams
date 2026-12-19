use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{Context, Render, SharedString, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

use super::TeamAction;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamTabViewModel {
    pub team_id: String,
    pub channel_id: String,
    pub team_name: String,
    pub channel_name: String,
    pub name: String,
    pub app_name: String,
    pub url: String,
}

type ActionHandler = Rc<dyn Fn(TeamAction)>;

pub struct TeamChannelTabs {
    pub theme: Theme,
    pub locale: Locale,
    team_id: String,
    channel_id: String,
    pub team_name: String,
    pub channel_name: String,
    pub tabs: Vec<TeamTabViewModel>,
    pub notice: Option<String>,
    pub loading: bool,
    pub issue: Option<String>,
    action_handler: Option<ActionHandler>,
}

impl TeamChannelTabs {
    pub(crate) fn modal_dialog_open(&self) -> bool {
        false
    }

    pub(crate) fn dismiss_modal_dialog(&mut self, _: &mut Context<Self>) {}

    pub fn new(
        theme: Theme,
        locale: Locale,
        team: impl Into<String>,
        channel: impl Into<String>,
    ) -> Self {
        Self {
            theme,
            locale,
            team_id: String::new(),
            channel_id: String::new(),
            team_name: team.into(),
            channel_name: channel.into(),
            tabs: Vec::new(),
            notice: None,
            loading: false,
            issue: None,
            action_handler: None,
        }
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(TeamAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    fn emit(&self, action: TeamAction) {
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
    }

    pub fn set_context(
        &mut self,
        team_id: impl Into<String>,
        channel_id: impl Into<String>,
        team: impl Into<String>,
        channel: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let team_id = team_id.into();
        let channel_id = channel_id.into();
        let team = team.into();
        let channel = channel.into();
        if self.team_id == team_id
            && self.channel_id == channel_id
            && self.team_name == team
            && self.channel_name == channel
        {
            return;
        }
        self.team_id = team_id;
        self.channel_id = channel_id;
        self.team_name = team;
        self.channel_name = channel;
        self.tabs.clear();
        self.loading = !self.channel_id.is_empty();
        self.issue = None;
        self.notice = None;
        cx.notify();
    }

    pub fn replace_tabs(&mut self, tabs: Vec<TeamTabViewModel>) {
        self.tabs = tabs;
    }

    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    pub fn set_issue(&mut self, issue: Option<String>) {
        self.issue = issue;
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale) {
        self.theme = theme;
        self.locale = locale;
    }

    pub fn tabs_for_context(&self) -> Vec<(usize, &TeamTabViewModel)> {
        self.tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.team_id == self.team_id && tab.channel_id == self.channel_id)
            .collect()
    }

    fn request_refresh(&mut self, cx: &mut Context<Self>) {
        if self.team_id.is_empty() || self.channel_id.is_empty() || self.loading {
            return;
        }
        self.loading = true;
        self.issue = None;
        self.notice = None;
        self.emit(TeamAction::LoadChannelTabs {
            team_id: self.team_id.clone(),
            channel_id: self.channel_id.clone(),
            request_id: uuid::Uuid::new_v4().to_string(),
        });
        cx.notify();
    }

    fn open_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((_, tab)) = self
            .tabs_for_context()
            .into_iter()
            .find(|(tab_index, _)| *tab_index == index)
        else {
            return;
        };
        if trusted_channel_tab_url(&tab.url).is_none() {
            return;
        }
        self.emit(TeamAction::OpenChannelTab {
            web_url: tab.url.clone(),
        });
        cx.notify();
    }
}

fn trusted_channel_tab_url(value: &str) -> Option<String> {
    let url = url::Url::parse(value).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !matches!(
            url.host_str(),
            Some("teams.microsoft.com" | "teams.cloud.microsoft")
        )
        || !url.path().starts_with("/l/channel/")
    {
        return None;
    }
    Some(url.to_string())
}

pub(super) fn render_preview(
    theme: Theme,
    locale: Locale,
    tabs: &[TeamTabViewModel],
) -> impl IntoElement {
    let rows = tabs.iter().map(|tab| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(8.))
            .bg(theme.color("chatList"))
            .child(fluent_icon("WindowHeaderHorizontalRegular", "brand", 16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(11.)).child(tab.name.clone()))
                    .child(
                        div()
                            .text_size(px(9.))
                            .text_color(rgb(theme.muted))
                            .child(tab.app_name.clone()),
                    ),
            )
    });
    div()
        .flex()
        .flex_col()
        .size_full()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::BOLD)
                .child(tr(locale, "channel-tabs.heading", "Apps e guias")),
        )
        .children(rows)
        .when(tabs.is_empty(), |element| {
            element.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        locale,
                        "channel-tabs.empty",
                        "Este canal não tem apps ou guias fixados.",
                    )),
            )
        })
}

impl Render for TeamChannelTabs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.teams.channel_tabs");
        let theme = self.theme;
        let locale = self.locale;
        let visible = self.tabs_for_context();
        let has_tabs = !visible.is_empty();
        let rows = visible.into_iter().map(|(index, tab)| {
            let name = tab.name.clone();
            let app_name = tab.app_name.clone();
            let url = tab.url.clone();
            let can_open = trusted_channel_tab_url(&url).is_some();
            let open_label = tr(locale, "channel-tabs.open", "Abrir no Teams");
            div()
                .id(SharedString::from(format!("team-channel-tab-{index}")))
                .flex()
                .items_center()
                .gap(px(10.))
                .w(px(300.))
                .min_h(px(66.))
                .p(px(10.))
                .rounded(px(9.))
                .bg(theme.color("chatList"))
                .border_1()
                .border_color(rgb(theme.line))
                .child(fluent_icon("WindowHeaderHorizontalRegular", "brand", 18.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .truncate()
                                .child(name),
                        )
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(rgb(theme.muted))
                                .truncate()
                                .child(if app_name.is_empty() {
                                    url.clone()
                                } else {
                                    app_name
                                }),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("team-tab-open-{index}")))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(5.))
                        .text_color(rgb(if can_open {
                            theme.brand_bright
                        } else {
                            theme.muted
                        }))
                        .child(fluent_icon("OpenRegular", "brand", 15.0))
                        .tooltip(move |_, cx| {
                            cx.new(|_| StyledToolTip::new(theme, open_label.clone()))
                                .into()
                        })
                        .when(can_open, |button| {
                            button
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_tab(index, cx);
                                }))
                        }),
                )
        });
        let empty = div()
            .w_full()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.))
            .text_color(rgb(theme.muted))
            .child(tr(
                locale,
                "channel-tabs.empty",
                "Este canal não tem apps ou guias fixados.",
            ));
        let team_id = self.team_id.clone();
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.background))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(48.))
                    .px(px(14.))
                    .gap(px(7.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(fluent_icon("WindowHeaderHorizontalRegular", "brand", 16.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr(locale, "channel-tabs.heading", "Apps e guias")),
                    )
                    .child(
                        div()
                            .id("team-tabs-refresh")
                            .px(px(9.))
                            .py(px(6.))
                            .rounded(px(5.))
                            .bg(theme.color("chatList"))
                            .text_size(px(9.))
                            .text_color(rgb(theme.brand_bright))
                            .child(tr(locale, "channel-tabs.refresh", "Atualizar"))
                            .when(!self.loading && !team_id.is_empty(), |button| {
                                button
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.request_refresh(cx);
                                    }))
                            }),
                    ),
            )
            .when(self.loading, |element| {
                element.child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .text_size(px(9.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "channel-tabs.loading", "Carregando guias…")),
                )
            })
            .when_some(self.issue.clone(), |element, issue| {
                element.child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .text_size(px(9.))
                        .text_color(rgb(theme.danger))
                        .child(issue),
                )
            })
            .child(
                div()
                    .id("team-channel-tabs-list")
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .flex_1()
                    .gap(px(9.))
                    .p(px(14.))
                    .overflow_y_scroll()
                    .children(rows)
                    .when(
                        !has_tabs && !self.loading && self.issue.is_none(),
                        |element| element.child(empty),
                    ),
            )
    }
}
