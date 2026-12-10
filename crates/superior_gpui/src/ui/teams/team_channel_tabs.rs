use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::Theme,
};
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Render, SharedString, Window, div,
    prelude::*, px, rgb,
};
use std::rc::Rc;

use super::team_text_field::TeamTextField;

#[derive(Clone, Debug, Default)]
pub struct TeamTabViewModel {
    pub team_name: String,
    pub channel_name: String,
    pub name: String,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamTabDialog {
    OpenExternalDisabled,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamTabIntent {
    ToggleAdd,
    SetName(String),
    SetUrl(String),
    AddSite,
    CancelAdd,
    OpenDisabled(usize),
    RemoveRequested(usize),
    ConfirmOpenDisabled,
    ConfirmRemove,
    CancelDialog,
}

pub(super) struct TeamTabsPreviewState<'a> {
    pub add_open: bool,
    pub name_input: &'a str,
    pub url_input: &'a str,
    pub selected_index: Option<usize>,
    pub dialog: Option<TeamTabDialog>,
    pub notice: Option<&'a str>,
    pub name_focus: Option<FocusHandle>,
    pub url_focus: Option<FocusHandle>,
}

pub struct TeamChannelTabs {
    pub theme: Theme,
    pub locale: Locale,
    pub team_name: String,
    pub channel_name: String,
    pub tabs: Vec<TeamTabViewModel>,
    pub notice: Option<String>,
    pub add_open: bool,
    pub name_input: String,
    pub url_input: String,
    pub selected_index: Option<usize>,
    pub dialog: Option<TeamTabDialog>,
    pub loading: bool,
    pub issue: Option<String>,
    name_input_field: Option<Entity<TeamTextField>>,
    url_input_field: Option<Entity<TeamTextField>>,
    dialog_focus: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    dialog_was_open: bool,
}

impl TeamChannelTabs {
    pub fn new(
        theme: Theme,
        locale: Locale,
        team: impl Into<String>,
        channel: impl Into<String>,
    ) -> Self {
        let team_name = team.into();
        let channel_name = channel.into();
        Self {
            theme,
            locale,
            tabs: demo_tabs(),
            team_name,
            channel_name,
            notice: None,
            add_open: false,
            name_input: String::new(),
            url_input: String::new(),
            selected_index: None,
            dialog: None,
            loading: false,
            issue: None,
            name_input_field: None,
            url_input_field: None,
            dialog_focus: None,
            previous_focus: None,
            dialog_was_open: false,
        }
    }

    pub fn set_context(
        &mut self,
        team: impl Into<String>,
        channel: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let team = team.into();
        let channel = channel.into();
        if self.team_name == team && self.channel_name == channel {
            return;
        }
        self.team_name = team;
        self.channel_name = channel;
        cx.notify();
    }

    pub fn set_tabs(&mut self, tabs: Vec<TeamTabViewModel>) {
        self.tabs = tabs;
        self.selected_index = None;
    }

    pub fn replace_tabs(&mut self, tabs: Vec<TeamTabViewModel>, cx: &mut Context<Self>) {
        self.set_tabs(tabs);
        cx.notify();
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
            .filter(|(_, tab)| {
                tab.team_name == self.team_name && tab.channel_name == self.channel_name
            })
            .collect()
    }

    pub fn add_site(&mut self, name: &str, url: &str) -> bool {
        let clean_name = name.trim();
        let clean_url = url.trim();
        if clean_name.is_empty() || clean_url.is_empty() || !valid_https_url(clean_url) {
            self.notice = Some("Informe um nome e um endereço HTTPS válido.".into());
            return false;
        }
        if self.tabs.iter().any(|tab| {
            tab.team_name == self.team_name
                && tab.channel_name == self.channel_name
                && tab.url == clean_url
        }) {
            self.notice = Some("Este site já está adicionado ao canal.".into());
            return false;
        }
        self.tabs.push(TeamTabViewModel {
            team_name: self.team_name.clone(),
            channel_name: self.channel_name.clone(),
            name: clean_name.chars().take(50).collect(),
            url: clean_url.chars().take(2048).collect(),
        });
        self.notice = Some("Guia adicionada nesta demonstração local.".into());
        self.name_input.clear();
        self.url_input.clear();
        self.add_open = false;
        true
    }

    pub fn request_open(&mut self, index: usize) -> bool {
        if self.tab_is_visible(index) {
            self.selected_index = Some(index);
            self.dialog = Some(TeamTabDialog::OpenExternalDisabled);
            true
        } else {
            false
        }
    }

    pub fn confirm_open_disabled(&mut self) {
        self.notice = Some(
            tr(
                self.locale,
                "channel-tabs.externalDisabled",
                "A abertura de sites externos está desativada nesta versão simulada.",
            )
            .to_string(),
        );
        self.dialog = None;
    }

    pub fn request_remove(&mut self, index: usize) -> bool {
        if self.tab_is_visible(index) {
            self.selected_index = Some(index);
            self.dialog = Some(TeamTabDialog::Remove);
            true
        } else {
            false
        }
    }

    pub fn remove_selected(&mut self) -> Option<TeamTabViewModel> {
        let index = self.selected_index?;
        if !self.tab_is_visible(index) {
            return None;
        }
        let tab = self.tabs.remove(index);
        self.selected_index = None;
        self.dialog = None;
        self.notice = Some(
            tr(
                self.locale,
                "channel-tabs.removedLocal",
                "Guia removida desta demonstração local.",
            )
            .to_string(),
        );
        Some(tab)
    }

    fn tab_is_visible(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|tab| {
            tab.team_name == self.team_name && tab.channel_name == self.channel_name
        })
    }

    fn set_add_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.add_open = open;
        if open {
            if let Some(field) = &self.name_input_field {
                window.focus(&field.read(cx).focus_handle(), cx);
            }
        }
        cx.notify();
    }

    fn edit_name(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        edit_field(&mut self.name_input, event, 50, &mut self.dialog, cx);
        let _ = window;
        cx.notify();
    }

    fn edit_url(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        edit_field(&mut self.url_input, event, 2048, &mut self.dialog, cx);
        let _ = window;
        cx.notify();
    }
}

fn edit_field(
    value: &mut String,
    event: &KeyDownEvent,
    limit: usize,
    dialog: &mut Option<TeamTabDialog>,
    _cx: &mut Context<TeamChannelTabs>,
) {
    if event.keystroke.key == "backspace" {
        value.pop();
    } else if event.keystroke.key == "escape" {
        *dialog = None;
    } else if !event.keystroke.modifiers.control
        && !event.keystroke.modifiers.platform
        && let Some(character) = event.keystroke.key_char.as_ref()
        && value.chars().count() < limit
    {
        value.push_str(character);
    }
}

fn valid_https_url(value: &str) -> bool {
    value
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
}

fn demo_tabs() -> Vec<TeamTabViewModel> {
    [
        ("Quadro de tarefas", "https://example.test/board"),
        ("Notas da equipe", "https://example.test/notes"),
    ]
    .into_iter()
    .map(|(name, url)| TeamTabViewModel {
        team_name: "Devs Sem Líderes".into(),
        channel_name: "Geral".into(),
        name: name.into(),
        url: url.into(),
    })
    .collect()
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
            .gap(px(9.))
            .p(px(11.))
            .rounded(px(7.))
            .bg(rgb(theme.surface2))
            .child(fluent_icon("WindowHeaderHorizontalRegular", "brand", 18.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tab.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(8.))
                            .text_color(rgb(theme.muted))
                            .child(tab.url.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(fluent_icon("OpenRegular", "muted", 14.0))
                    .child(fluent_icon("DismissRegular", "muted", 14.0)),
            )
    });
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(8.))
        .p(px(12.))
        .rounded(px(7.))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.line))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pb(px(7.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(tr(locale, "channel-tabs.heading", "Apps e guias")),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.brand_bright))
                        .child("＋ Adicionar site"),
                ),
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
                        "Nenhum app ou guia foi encontrado",
                    )),
            )
        })
        .child(div().flex_1())
        .child(
            div()
                .text_size(px(8.))
                .text_color(rgb(theme.muted))
                .child(tr(locale, "channel-tabs.localNotice", "Apps e guias")),
        )
}

pub(super) fn render_preview_with_actions<T: 'static>(
    theme: Theme,
    locale: Locale,
    team_name: &str,
    channel_name: &str,
    tabs: &[TeamTabViewModel],
    state: TeamTabsPreviewState<'_>,
    cx: &Context<T>,
    on_action: impl Fn(&mut T, TeamTabIntent, &mut Context<T>) + 'static,
) -> impl IntoElement {
    let on_action: Rc<dyn Fn(&mut T, TeamTabIntent, &mut Context<T>)> = Rc::new(on_action);
    let visible = tabs
        .iter()
        .enumerate()
        .filter(|(_, tab)| tab.team_name == team_name && tab.channel_name == channel_name)
        .collect::<Vec<_>>();
    let is_empty = visible.is_empty();
    let rows = visible.iter().map(|(index, tab)| {
        let index = *index;
        div()
            .id(SharedString::from(format!("team-tabs-preview-row-{index}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(66.))
            .p(px(9.))
            .rounded(px(8.))
            .bg(rgb(theme.surface2))
            .border_1()
            .border_color(rgb(theme.line))
            .child(fluent_icon("WindowHeaderHorizontalRegular", "brand", 18.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tab.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(8.))
                            .text_color(rgb(theme.muted))
                            .child(tab.url.clone()),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "team-tabs-preview-open-{index}"
                    )))
                    .px(px(6.))
                    .text_color(rgb(theme.brand_bright))
                    .child(fluent_icon("OpenRegular", "brand", 14.0))
                    .on_click(tab_preview_click(
                        cx,
                        on_action.clone(),
                        TeamTabIntent::OpenDisabled(index),
                    )),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "team-tabs-preview-remove-{index}"
                    )))
                    .px(px(6.))
                    .text_color(rgb(theme.muted))
                    .child(fluent_icon("DismissRegular", "muted", 14.0))
                    .on_click(tab_preview_click(
                        cx,
                        on_action.clone(),
                        TeamTabIntent::RemoveRequested(index),
                    )),
            )
    });
    let add_action = TeamTabIntent::ToggleAdd;
    let add_panel = if state.add_open {
        let name_focus = state.name_focus.clone();
        let url_focus = state.url_focus.clone();
        let name_value = state.name_input.to_owned();
        let url_value = state.url_input.to_owned();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .bg(rgb(theme.background))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(6.))
                        .child(tab_text_field(
                            cx,
                            &on_action,
                            locale,
                            theme,
                            "team-tabs-preview-name",
                            "channel-tabs.tabName",
                            "Nome da guia",
                            name_value,
                            50,
                            TeamTabIntent::SetName,
                            name_focus.as_ref(),
                        ))
                        .child(tab_text_field(
                            cx,
                            &on_action,
                            locale,
                            theme,
                            "team-tabs-preview-url",
                            "channel-tabs.url",
                            "https://example.com",
                            url_value,
                            2048,
                            TeamTabIntent::SetUrl,
                            url_focus.as_ref(),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .id("team-tabs-preview-add")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(theme.brand))
                                .text_size(px(9.))
                                .text_color(rgb(0xffffff))
                                .child(tr(locale, "channel-tabs.add", "Adicionar"))
                                .on_click(tab_preview_click(
                                    cx,
                                    on_action.clone(),
                                    TeamTabIntent::AddSite,
                                )),
                        )
                        .child(
                            div()
                                .id("team-tabs-preview-cancel-add")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(theme.surface2))
                                .text_size(px(9.))
                                .child(tr(locale, "channel-tabs.cancel", "Cancelar"))
                                .on_click(tab_preview_click(
                                    cx,
                                    on_action.clone(),
                                    TeamTabIntent::CancelAdd,
                                )),
                        ),
                ),
        )
    } else {
        None
    }
    .map(|panel| panel.into_any_element());
    let dialog = state
        .dialog
        .map(|kind| {
            let title = match kind {
                TeamTabDialog::OpenExternalDisabled => {
                    tr(locale, "channel-tabs.open", "Abrir site")
                }
                TeamTabDialog::Remove => tr(locale, "channel-tabs.confirmUnpin", "Remover guia?"),
            };
            let body = match kind {
                TeamTabDialog::OpenExternalDisabled => tr(
                    locale,
                    "channel-tabs.externalDisabled",
                    "O destino é um recurso externo e permanece desativado nesta demonstração.",
                )
                .to_string(),
                TeamTabDialog::Remove => {
                    let name = state
                        .selected_index
                        .and_then(|index| tabs.get(index))
                        .map(|tab| tab.name.as_str())
                        .unwrap_or("guia deste canal");
                    format!("Remover “{name}” deste canal?")
                }
            };
            let accept = if kind == TeamTabDialog::Remove {
                TeamTabIntent::ConfirmRemove
            } else {
                TeamTabIntent::ConfirmOpenDisabled
            };
            div()
                .flex()
                .flex_col()
                .w(px(380.))
                .gap(px(10.))
                .p(px(17.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(body),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(7.))
                        .child(
                            div()
                                .id("team-tabs-preview-dialog-cancel")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(theme.surface2))
                                .text_size(px(9.))
                                .child(tr(locale, "common.cancel", "Cancelar"))
                                .on_click(tab_preview_click(
                                    cx,
                                    on_action.clone(),
                                    TeamTabIntent::CancelDialog,
                                )),
                        )
                        .child(
                            div()
                                .id("team-tabs-preview-dialog-confirm")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(if kind == TeamTabDialog::Remove {
                                    theme.danger
                                } else {
                                    theme.brand
                                }))
                                .text_size(px(9.))
                                .text_color(rgb(0xffffff))
                                .child(if kind == TeamTabDialog::Remove {
                                    tr(locale, "common.yes", "Sim")
                                } else {
                                    tr(locale, "common.ok", "OK")
                                })
                                .on_click(tab_preview_click(cx, on_action.clone(), accept)),
                        ),
                )
        })
        .map(|dialog| dialog.into_any_element());
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(0.))
        .rounded(px(7.))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.line))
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
                        .id("team-tabs-preview-toggle-add")
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .bg(rgb(theme.surface2))
                        .text_size(px(9.))
                        .text_color(rgb(theme.brand_bright))
                        .child(tr(locale, "channel-tabs.addSite", "＋ Adicionar site"))
                        .on_click(tab_preview_click(cx, on_action.clone(), add_action)),
                ),
        )
        .when(add_panel.is_some(), |element| {
            element
                .child(add_panel.unwrap_or_else(|| div().into_any_element()))
                .child(
                    div()
                        .px(px(14.))
                        .pb(px(5.))
                        .text_size(px(8.))
                        .text_color(rgb(theme.muted))
                        .child("Os sites ficam registrados localmente; abrir a URL externa está desativado."),
                )
        })
        .children(rows)
        .when(is_empty, |element| {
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
                        "Nenhum app ou guia foi encontrado",
                    )),
            )
        })
        .when(state.notice.is_some(), |element| {
            element.child(
                div()
                    .h(px(26.))
                    .px(px(14.))
                    .text_size(px(9.))
                    .text_color(rgb(theme.muted))
                    .child(state.notice.unwrap_or_default().to_owned()),
            )
        })
        .when(dialog.is_some(), |element| {
            element.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x00000066))
                    .child(dialog.unwrap_or_else(|| div().into_any_element())),
            )
        })
}

fn tab_preview_click<T: 'static>(
    cx: &Context<T>,
    on_action: Rc<dyn Fn(&mut T, TeamTabIntent, &mut Context<T>)>,
    action: TeamTabIntent,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |this, _, _, cx| on_action(this, action.clone(), cx))
}

#[allow(clippy::too_many_arguments)]
fn tab_text_field<T: 'static>(
    cx: &Context<T>,
    on_action: &Rc<dyn Fn(&mut T, TeamTabIntent, &mut Context<T>)>,
    locale: Locale,
    theme: Theme,
    id: &'static str,
    placeholder_key: &'static str,
    placeholder: &'static str,
    value: String,
    limit: usize,
    intent: fn(String) -> TeamTabIntent,
    focus: Option<&FocusHandle>,
) -> impl IntoElement {
    let mut field = div()
        .id(id)
        .h(px(32.))
        .px(px(8.))
        .rounded(px(4.))
        .bg(rgb(theme.surface2))
        .text_size(px(9.))
        .child(if value.is_empty() {
            tr(locale, placeholder_key, placeholder)
        } else {
            value.clone().into()
        });
    if let Some(focus) = focus {
        let focus = focus.clone();
        field = field.track_focus(&focus).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_, _, window, cx| {
                window.focus(&focus, cx);
            }),
        );
    }
    let on_action_for_key = on_action.clone();
    field.on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
        let mut next = value.clone();
        if event.keystroke.key == "backspace" {
            next.pop();
        } else if !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.platform
            && let Some(character) = event.keystroke.key_char.as_ref()
            && next.chars().count() < limit
        {
            next.push_str(character);
        }
        on_action_for_key(this, intent(next), cx);
    }))
}

impl Render for TeamChannelTabs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.dialog.is_none() && self.dialog_was_open {
            if let (Some(focus), Some(previous)) = (&self.dialog_focus, self.previous_focus.take())
            {
                if focus.contains_focused(window, cx) {
                    window.focus(&previous, cx);
                }
            }
            self.dialog_was_open = false;
        }
        let t = self.theme;
        let l = self.locale;
        let weak_self = cx.entity().downgrade();
        if self.name_input_field.is_none() {
            let weak = weak_self.clone();
            let initial = self.name_input.clone();
            self.name_input_field = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "channel-tabs.tabName",
                    "Nome da guia",
                    initial,
                    Some(50),
                    32.,
                    rgb(t.surface2),
                    t.line,
                    true,
                    move |text, app| {
                        if let Some(view) = weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                this.name_input = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-tab-name-input")
            }));
        }
        if self.url_input_field.is_none() {
            let weak = weak_self.clone();
            let initial = self.url_input.clone();
            self.url_input_field = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "channel-tabs.url",
                    "https://example.com",
                    initial,
                    Some(2048),
                    32.,
                    rgb(t.surface2),
                    t.line,
                    true,
                    move |text, app| {
                        if let Some(view) = weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                this.url_input = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-tab-url-input")
            }));
        }
        let name_input_field = self.name_input_field.as_ref().unwrap().clone();
        let name_input = self.name_input.clone();
        let name_placeholder = tr(l, "channel-tabs.tabName", "Nome da guia").to_string();
        name_input_field.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(name_input, field_cx);
            field.configure(true, Some(50), Some(name_placeholder), field_cx);
        });
        let url_input_field = self.url_input_field.as_ref().unwrap().clone();
        let url_input = self.url_input.clone();
        let url_placeholder = tr(l, "channel-tabs.url", "https://example.com").to_string();
        url_input_field.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(url_input, field_cx);
            field.configure(true, Some(2048), Some(url_placeholder), field_cx);
        });
        let can_add = !self.name_input.trim().is_empty() && !self.url_input.trim().is_empty();
        let card_width = px(((window.bounds().size.width - px(355.)) / px(2.)).clamp(210., 320.));
        let visible = self.tabs_for_context();
        let rows = visible.iter().map(|(index, tab)| {
            let index = *index;
            let tab = (*tab).clone();
            div()
                .id(SharedString::from(format!("team-channel-tab-{index}")))
                .flex()
                .items_center()
                .gap(px(8.))
                .w(card_width)
                .h(px(66.))
                .mb(px(3.))
                .p(px(9.))
                .rounded(px(9.))
                .bg(t.color("chatList"))
                .border_1()
                .border_color(rgb(t.line))
                .child(fluent_icon("WindowHeaderHorizontalRegular", "brand", 18.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .truncate()
                                .child(tab.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(8.))
                                .text_color(rgb(t.muted))
                                .truncate()
                                .child(tab.url.clone()),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("team-tab-open-{index}")))
                        .px(px(6.))
                        .text_color(rgb(t.brand_bright))
                        .child(fluent_icon("OpenRegular", "brand", 14.0))
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(t, tr(l, "channel-tabs.open", "Abrir site"))
                            })
                            .into()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_open(index);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("team-tab-remove-{index}")))
                        .px(px(6.))
                        .text_color(rgb(t.muted))
                        .child(fluent_icon("DismissRegular", "muted", 14.0))
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(t, tr(l, "channel-tabs.unpin", "Remover guia"))
                            })
                            .into()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_remove(index);
                            cx.notify();
                        })),
                )
        });
        let rows = div()
            .id("team-channel-tabs-list")
            .flex()
            .flex_row()
            .flex_wrap()
            .flex_1()
            .gap(px(9.))
            .p(px(14.))
            .overflow_y_scroll()
            .children(rows)
            .when(visible.is_empty(), |element| {
                element.child(
                    div()
                        .w_full()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child(tr(
                            l,
                            "channel-tabs.empty",
                            "Nenhum app ou guia foi encontrado",
                        )),
                )
            });
        let add_panel = div().when(self.add_open, |element| {
            element
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .bg(t.color("chatList"))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(6.))
                        .child(div().child(name_input_field.clone()))
                        .child(div().child(url_input_field.clone())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .id("team-tab-add")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(if can_add { t.brand } else { t.muted2 }))
                                .text_size(px(9.))
                                .text_color(rgb(0xffffff))
                                .child(tr(l, "channel-tabs.add", "Adicionar"))
                                .when(can_add, |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| {
                                        let name = this.name_input.clone();
                                        let url = this.url_input.clone();
                                        this.add_site(&name, &url);
                                        cx.notify();
                                    }))
                                }),
                        )
                        .child(
                            div()
                                .id("team-tab-cancel-add")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(t.surface2))
                                .text_size(px(9.))
                                .child(tr(l, "channel-tabs.cancel", "Cancelar"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_add_open(false, window, cx);
                                })),
                        ),
                )
        });
        let dialog = self
            .dialog
            .map(|kind| {
                let title = match kind {
                    TeamTabDialog::OpenExternalDisabled => tr(l, "channel-tabs.open", "Abrir site"),
                    TeamTabDialog::Remove => tr(l, "channel-tabs.confirmUnpin", "Remover guia?"),
                };
                let body = match kind {
                    TeamTabDialog::OpenExternalDisabled => tr(
                        l,
                        "channel-tabs.externalDisabled",
                        "O destino é um recurso externo e permanece desativado nesta demonstração.",
                    ),
                    TeamTabDialog::Remove => {
                        let tab_name = self
                            .selected_index
                            .and_then(|index| self.tabs.get(index))
                            .map(|tab| tab.name.clone())
                            .unwrap_or_else(|| "guia deste canal".into());
                        format!("Remover “{tab_name}” deste canal?").into()
                    }
                };
                div()
                    .flex()
                    .flex_col()
                    .w(px(380.))
                    .gap(px(10.))
                    .p(px(17.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(t.muted))
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(7.))
                            .child(
                                div()
                                    .id("team-tab-dialog-cancel")
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(4.))
                                    .bg(rgb(t.surface2))
                                    .text_size(px(9.))
                                    .child(tr(l, "common.cancel", "Cancelar"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dialog = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("team-tab-dialog-accept")
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(4.))
                                    .bg(rgb(if kind == TeamTabDialog::Remove {
                                        t.danger
                                    } else {
                                        t.brand
                                    }))
                                    .text_size(px(9.))
                                    .text_color(rgb(0xffffff))
                                    .child(if kind == TeamTabDialog::Remove {
                                        tr(l, "common.yes", "Sim")
                                    } else {
                                        tr(l, "common.ok", "OK")
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if kind == TeamTabDialog::Remove {
                                            this.remove_selected();
                                        } else {
                                            this.confirm_open_disabled();
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
            })
            .map(|dialog| dialog.into_any_element());
        let dialog_focus = self.dialog.map(|_| {
            let focus = self
                .dialog_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            if !self.dialog_was_open {
                self.previous_focus = window.focused(cx);
                window.focus(&focus, cx);
                self.dialog_was_open = true;
            }
            focus
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(t.background))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(48.))
                    .px(px(14.))
                    .gap(px(7.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(fluent_icon("WindowHeaderHorizontalRegular", "brand", 16.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr(l, "channel-tabs.heading", "Apps e guias")),
                    )
                    .child(
                        div()
                            .id("team-tabs-toggle-add")
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(4.))
                            .bg(rgb(t.surface2))
                            .text_size(px(9.))
                            .text_color(rgb(t.brand_bright))
                            .child(tr(l, "channel-tabs.addSite", "＋ Adicionar site"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let open = !this.add_open;
                                this.set_add_open(open, window, cx);
                            })),
                    ),
            )
            .when(self.add_open, |element| {
                element
                    .child(add_panel)
                    .child(
                        div()
                            .px(px(14.))
                            .pb(px(5.))
                            .text_size(px(8.))
                            .text_color(rgb(t.muted))
                            .child("Os sites ficam registrados localmente; abrir a URL externa está desativado."),
                    )
            })
            .when(self.loading, |element| {
                element.child(
                    div()
                        .px(px(14.))
                        .py(px(6.))
                        .text_size(px(9.))
                        .text_color(rgb(t.muted))
                        .child(tr(l, "channel-tabs.loading", "Carregando guias…")),
                )
            })
            .when(self.issue.is_some(), |element| {
                element.child(
                    div()
                        .px(px(14.))
                        .py(px(6.))
                        .text_size(px(9.))
                        .text_color(rgb(t.danger))
                        .child(self.issue.clone().unwrap_or_default()),
                )
            })
            .child(rows)
            .when(self.notice.is_some(), |element| {
                element.child(
                    div()
                        .h(px(26.))
                        .px(px(14.))
                        .text_size(px(9.))
                        .text_color(rgb(t.muted))
                        .child(self.notice.clone().unwrap_or_default()),
                )
            })
            .when(dialog.is_some(), |element| {
                let focus = dialog_focus.clone();
                element.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::rgba(0x00000066))
                        .when_some(focus, |overlay, focus| {
                            overlay
                                .track_focus(&focus)
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if event.keystroke.key == "escape" {
                                        this.dialog = None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(dialog.unwrap_or_else(|| div().into_any_element())),
                )
            })
    }
}
