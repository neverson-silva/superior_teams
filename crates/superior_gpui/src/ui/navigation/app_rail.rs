use gpui::{Context, Render, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

use super::notification_badge::render_icon_with_badge;
use crate::ui::{
    assets::{app_rail_image, rail_tool_icon, tinted_fluent_icon},
    i18n::{Locale, tr, tr_args},
    shared::StyledToolTip,
    theme::Theme,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationTarget {
    Activity,
    Teams,
    Calendar,
    Chat,
    Calls,
    Settings,
    VivaEngage,
    OneDrive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationIntent {
    Navigate(NavigationTarget),
    OpenExternal(NavigationTarget),
}

pub struct AppRailView {
    pub theme: Theme,
    pub locale: Locale,
    pub current_page: NavigationTarget,
    pub unread_count: usize,
    pub activity_unread_count: usize,
    pub activity_notice: bool,
    pub last_intent: Option<NavigationIntent>,
    selection_visible: bool,
    intent_handler: Option<Rc<dyn Fn(NavigationIntent)>>,
}

impl AppRailView {
    pub fn new(theme: Theme, locale: Locale, current_page: NavigationTarget) -> Self {
        Self {
            theme,
            locale,
            current_page,
            unread_count: 0,
            activity_unread_count: 0,
            activity_notice: false,
            last_intent: None,
            selection_visible: true,
            intent_handler: None,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(NavigationIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(NavigationIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_page(&mut self, page: NavigationTarget, cx: &mut Context<Self>) {
        self.current_page = page;
        cx.notify();
    }

    pub(crate) fn set_selection_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.selection_visible != visible {
            self.selection_visible = visible;
            cx.notify();
        }
    }

    pub fn take_intent(&mut self) -> Option<NavigationIntent> {
        self.last_intent.take()
    }

    pub fn set_unread_counts(
        &mut self,
        unread_count: usize,
        activity_unread_count: usize,
        cx: &mut Context<Self>,
    ) {
        let activity_notice = activity_unread_count > 0;
        if self.unread_count == unread_count
            && self.activity_unread_count == activity_unread_count
            && self.activity_notice == activity_notice
        {
            return;
        }
        self.unread_count = unread_count;
        self.activity_unread_count = activity_unread_count;
        self.activity_notice = activity_notice;
        cx.notify();
    }

    fn navigate(&mut self, target: NavigationTarget, external: bool) {
        let intent = if external {
            NavigationIntent::OpenExternal(target)
        } else {
            NavigationIntent::Navigate(target)
        };
        self.last_intent = Some(intent);
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn destination_label(&self, target: NavigationTarget) -> gpui::SharedString {
        let (key, fallback) = match target {
            NavigationTarget::Activity => ("app-rail.activity", "Atividade"),
            NavigationTarget::Teams => ("app-rail.teams", "Equipes"),
            NavigationTarget::Calendar => ("app-rail.calendar", "Calendário"),
            NavigationTarget::Chat => ("app-rail.chat", "Chat"),
            NavigationTarget::Calls => ("app-rail.calls", "Chamadas"),
            NavigationTarget::Settings => ("app-rail.settings", "Configurações"),
            NavigationTarget::VivaEngage => ("app-rail.vivaEngage", "Viva Engage"),
            NavigationTarget::OneDrive => ("app-rail.oneDrive", "OneDrive"),
        };
        tr(self.locale, key, fallback)
    }

    fn rail_item(
        &self,
        target: NavigationTarget,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let selected = self.selection_visible
            && self.current_page == target
            && matches!(
                target,
                NavigationTarget::Activity
                    | NavigationTarget::Teams
                    | NavigationTarget::Calendar
                    | NavigationTarget::Chat
            );
        let label = self.destination_label(target);
        let external = matches!(
            target,
            NavigationTarget::VivaEngage | NavigationTarget::OneDrive
        );
        let pending_target = target;
        let icon_color = if selected {
            theme.color_rgb("railActiveIcon")
        } else {
            theme.color_rgb("railInactiveIcon")
        };
        let icon = match target {
            NavigationTarget::Activity => tinted_fluent_icon(
                if selected {
                    "Alert24Filled"
                } else {
                    "Alert24Regular"
                },
                icon_color,
                24.0,
            ),
            NavigationTarget::Teams => tinted_fluent_icon(
                if selected {
                    "PeopleTeam24Filled"
                } else {
                    "PeopleTeam24Regular"
                },
                icon_color,
                24.0,
            ),
            NavigationTarget::Calendar => tinted_fluent_icon(
                if selected {
                    "CalendarMonth24Filled"
                } else {
                    "CalendarMonth24Regular"
                },
                icon_color,
                24.0,
            ),
            NavigationTarget::Chat => tinted_fluent_icon(
                if selected {
                    "Chat24Filled"
                } else {
                    "Chat24Regular"
                },
                icon_color,
                24.0,
            ),
            NavigationTarget::Calls => tinted_fluent_icon("Call24Regular", icon_color, 24.0),
            // 48×48 PNGs rendered at 24 logical px map 1:1 on 2x Retina (no upscaling blur).
            NavigationTarget::VivaEngage => app_rail_image("VivaEngage", 24.0, icon_color),
            NavigationTarget::OneDrive => app_rail_image("OneDrive", 24.0, icon_color),
            NavigationTarget::Settings => tinted_fluent_icon("Settings24Regular", icon_color, 24.0),
        };
        let badge_label = match target {
            NavigationTarget::Activity => {
                crate::application::activity_badge::format_rail_badge_count(
                    self.activity_unread_count,
                )
            }
            NavigationTarget::Chat => {
                crate::application::activity_badge::format_rail_badge_count(self.unread_count)
            }
            _ => None,
        };
        let icon_with_badge = render_icon_with_badge(theme, icon, badge_label.as_deref());
        let tooltip_label = if external {
            let service = label.to_string();
            tr_args(
                self.locale,
                "app-rail.openService",
                "Abrir {service} no navegador",
                [("service", service.as_str())],
            )
        } else {
            label
        };
        div()
            .w_full()
            .h(px(44.))
            .flex_none()
            .relative()
            .child(
                div()
                    .id(index)
                    .group("rail-hit")
                    .absolute()
                    .left(px(5.))
                    .right(px(5.))
                    .top_0()
                    .bottom_0()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .absolute()
                            .left(px(1.))
                            .right(px(1.))
                            .top_0()
                            .bottom_0()
                            .rounded(px(6.))
                            .group_hover("rail-hit", |style| style.bg(rgb(theme.surface2))),
                    )
                    .child(icon_with_badge)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if external {
                            this.navigate(pending_target, true);
                        } else if matches!(
                            pending_target,
                            NavigationTarget::Teams
                                | NavigationTarget::Calendar
                                | NavigationTarget::Chat
                        ) {
                            this.navigate(pending_target, false);
                        }
                        cx.notify();
                    }))
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, tooltip_label.clone()))
                            .into()
                    }),
            )
            .when(selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.))
                        .w(px(3.))
                        .h(px(28.))
                        .rounded(px(2.))
                        .bg(rgb(theme.color_rgb("railActiveIcon"))),
                )
            })
    }
}

impl Render for AppRailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let pressed = super::basic_tool_button_pressed(theme, window.appearance());
        let rail_width = if window.bounds().size.width < px(900.) {
            56.
        } else {
            66.
        };
        div()
            .w(px(rail_width))
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(12.))
            .pb(px(10.))
            .bg(rgb(theme.color_rgb("appRailMaterial")))
            .child(self.rail_item(NavigationTarget::VivaEngage, 0, cx))
            .child(self.rail_item(NavigationTarget::Activity, 1, cx))
            .child(self.rail_item(NavigationTarget::Teams, 2, cx))
            .child(self.rail_item(NavigationTarget::Calendar, 3, cx))
            .child(self.rail_item(NavigationTarget::Chat, 4, cx))
            .child(self.rail_item(NavigationTarget::Calls, 5, cx))
            .child(self.rail_item(NavigationTarget::OneDrive, 6, cx))
            .child(div().flex_1())
            .child(div().flex_none().w(px(32.)).h(px(1.)).bg(rgb(theme.line)))
            .child({
                let apps_label = tr(self.locale, "app-rail.apps", "Aplicativos");
                rail_tool_button("apps-button", "Apps24Regular", theme, pressed)
                    .on_click(|_, _, _| {})
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, apps_label.clone()))
                            .into()
                    })
            })
            .child({
                let settings_label = self.destination_label(NavigationTarget::Settings);
                let icon =
                    if self.selection_visible && self.current_page == NavigationTarget::Settings {
                        "Settings24Filled"
                    } else {
                        "Settings24Regular"
                    };
                rail_tool_button("rail-settings", icon, theme, pressed)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(NavigationTarget::Settings, false);
                        cx.notify();
                    }))
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, settings_label.clone()))
                            .into()
                    })
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(1.))
                    .bg(rgb(theme.line)),
            )
    }
}

fn rail_tool_button(
    id: &'static str,
    icon: &'static str,
    theme: Theme,
    pressed: gpui::Rgba,
) -> gpui::Stateful<gpui::Div> {
    // Qt Quick Basic ToolButton's 40×40 implicit size takes precedence over
    // the plain width/height in AppRail.qml's ColumnLayout.
    div()
        .id(id)
        .tab_index(0)
        .flex_none()
        .size(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(super::basic_tool_button_background(theme))
        .active(|style| style.bg(pressed))
        .focus_visible(|style| style.border_2().border_color(rgb(theme.brand)))
        .child(rail_tool_icon(icon, theme.muted))
}
