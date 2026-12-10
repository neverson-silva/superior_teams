use gpui::{Context, Render, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

use crate::ui::{
    assets::{app_rail_image, fluent_icon, rail_tool_icon},
    i18n::{Locale, tr, tr_args},
    shared::StyledToolTip,
    theme::{Theme, ThemeVariant},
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
            unread_count: 3,
            activity_notice: true,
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
                NavigationTarget::Teams | NavigationTarget::Calendar | NavigationTarget::Chat
            );
        let label = self.destination_label(target);
        let external = matches!(
            target,
            NavigationTarget::VivaEngage | NavigationTarget::OneDrive
        );
        let pending_target = target;
        let icon_tone = if selected || self.theme.variant == ThemeVariant::HighContrast {
            "brand"
        } else if self.theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let asset_name = match target {
            NavigationTarget::VivaEngage => Some("VivaEngage"),
            NavigationTarget::Activity => Some("Activity"),
            NavigationTarget::Teams => Some("Teams"),
            NavigationTarget::Calendar => Some("Calendar"),
            NavigationTarget::Chat => Some("Chat"),
            NavigationTarget::Calls => Some("Calls"),
            NavigationTarget::OneDrive => Some("OneDrive"),
            NavigationTarget::Settings => None,
        };
        let icon_name = match target {
            NavigationTarget::Activity => "Alert24Regular",
            NavigationTarget::Teams => {
                if selected {
                    "PeopleTeam24Filled"
                } else {
                    "PeopleTeam24Regular"
                }
            }
            NavigationTarget::Calendar => {
                if selected {
                    "CalendarMonth24Filled"
                } else {
                    "CalendarMonth24Regular"
                }
            }
            NavigationTarget::Chat => {
                if selected {
                    "Chat24Filled"
                } else {
                    "Chat24Regular"
                }
            }
            NavigationTarget::Calls => "Call24Regular",
            NavigationTarget::VivaEngage
            | NavigationTarget::OneDrive
            | NavigationTarget::Settings => "",
        };
        let use_asset = if target == NavigationTarget::Chat {
            selected
        } else {
            !selected && asset_name.is_some()
        };
        let icon = if use_asset {
            let asset_name = asset_name.expect("asset exists for the rail icon");
            app_rail_image(
                asset_name,
                30.0,
                if selected {
                    theme.brand_bright
                } else {
                    theme.muted
                },
            )
        } else {
            fluent_icon(icon_name, icon_tone, 24.0)
        };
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
                    .child(div().relative().child(icon))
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
                        .bg(rgb(theme.brand_bright)),
                )
            })
            .when(
                target == NavigationTarget::Activity && self.activity_notice,
                |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(7.))
                            .right(px(8.))
                            .size(px(7.))
                            .rounded_full()
                            .bg(rgb(theme.color_rgb("railNoticeBackground"))),
                    )
                },
            )
            .when(
                target == NavigationTarget::Chat && self.unread_count > 0,
                |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .right(px(5.))
                            .size(px(16.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(theme.brand))
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.color_rgb("textOnAccent")))
                            .child(self.unread_count.to_string()),
                    )
                },
            )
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
