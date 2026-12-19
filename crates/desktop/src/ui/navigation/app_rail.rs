use gpui::{
    Animation, AnimationExt, Context, KeyDownEvent, Render, Window, div, prelude::*, px, rgb,
};
#[cfg(target_os = "linux")]
use gpui::{ImageSource, ObjectFit, img};
use std::rc::Rc;
use std::time::Duration;

use super::notification_badge::render_icon_with_badge;
#[cfg(target_os = "linux")]
use crate::ui::chat::{PresenceBadgeVariant, avatar_image_source, avatar_presence_badge};
use crate::ui::{
    assets::{app_rail_image, tinted_fluent_icon},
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
    ProfileRequested,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RailPresentation {
    Expanded,
    #[default]
    Compact,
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
    presentation: RailPresentation,
    show_labels_preference: bool,
    auto_collapse_preference: bool,
    intent_handler: Option<Rc<dyn Fn(NavigationIntent)>>,
    #[cfg(target_os = "linux")]
    account_initials: String,
    #[cfg(target_os = "linux")]
    account_image: Option<ImageSource>,
    #[cfg(target_os = "linux")]
    account_presence: String,
    #[cfg(target_os = "linux")]
    account_presence_visible: bool,
    #[cfg(target_os = "linux")]
    account_menu_open: bool,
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
            presentation: RailPresentation::Compact,
            show_labels_preference: false,
            auto_collapse_preference: false,
            intent_handler: None,
            #[cfg(target_os = "linux")]
            account_initials: "?".to_owned(),
            #[cfg(target_os = "linux")]
            account_image: None,
            #[cfg(target_os = "linux")]
            account_presence: "unknown".to_owned(),
            #[cfg(target_os = "linux")]
            account_presence_visible: false,
            #[cfg(target_os = "linux")]
            account_menu_open: false,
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
        let _profile = crate::dev_profiling::profile_scope("ui.navigation.app_rail.set_page");
        self.current_page = page;
        self.presentation =
            presentation_after_navigation(self.presentation, self.auto_collapse_preference);
        cx.notify();
    }

    pub fn with_appearance_preferences(mut self, show_labels: bool, auto_collapse: bool) -> Self {
        self.show_labels_preference = show_labels;
        self.auto_collapse_preference = auto_collapse;
        self.presentation = if show_labels {
            RailPresentation::Expanded
        } else {
            RailPresentation::Compact
        };
        self
    }

    pub fn set_appearance_preferences(
        &mut self,
        show_labels: bool,
        auto_collapse: bool,
        cx: &mut Context<Self>,
    ) {
        if self.show_labels_preference == show_labels
            && self.auto_collapse_preference == auto_collapse
        {
            return;
        }
        if self.show_labels_preference != show_labels {
            self.presentation = if show_labels {
                RailPresentation::Expanded
            } else {
                RailPresentation::Compact
            };
        }
        self.show_labels_preference = show_labels;
        self.auto_collapse_preference = auto_collapse;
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
        let _profile =
            crate::dev_profiling::profile_scope("ui.navigation.app_rail.set_unread_counts");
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

    #[cfg(target_os = "linux")]
    pub(crate) fn set_account_identity(
        &mut self,
        name: &str,
        photo: &str,
        presence: &str,
        presence_visible: bool,
        cx: &mut Context<Self>,
    ) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.navigation.app_rail.set_account_identity");
        self.account_initials = account_initials(name);
        self.account_image = avatar_image_source(photo);
        self.account_presence = presence.to_owned();
        self.account_presence_visible = presence_visible;
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn set_account_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.account_menu_open != open {
            self.account_menu_open = open;
            cx.notify();
        }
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
            NavigationTarget::Teams => ("app-rail.teams", "Equipes e canais"),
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
        let display_label = label.clone();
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
        let expanded = self.presentation == RailPresentation::Expanded;
        let show_label = labels_visible(self.show_labels_preference, expanded);
        let item_height = if expanded { 58. } else { 44. };
        let reduce_motion = cx.reduce_motion();
        let rail_item = div()
            .w_full()
            .h(px(item_height))
            .flex_none()
            .relative()
            .child(
                div()
                    .id(index)
                    .group("rail-hit")
                    .absolute()
                    .role(gpui::Role::Button)
                    .tab_stop(true)
                    .focusable()
                    .aria_label(display_label.clone())
                    .focus_visible(|style| {
                        style
                            .border_2()
                            .border_color(rgb(theme.color_rgb("focusOutline")))
                    })
                    .left(px(5.))
                    .right(px(5.))
                    .top_0()
                    .bottom_0()
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(if show_label { 1. } else { 0. }))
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
                    .when(show_label, |item| {
                        item.child(
                            div()
                                .w_full()
                                .max_w(px(58.))
                                .px(px(1.))
                                .text_size(px(9.))
                                .line_height(px(11.))
                                .text_color(rgb(if selected {
                                    theme.color_rgb("railActiveIcon")
                                } else {
                                    theme.color_rgb("railInactiveIcon")
                                }))
                                .text_center()
                                .text_ellipsis()
                                .child(display_label),
                        )
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.navigate(pending_target, external);
                            if this.auto_collapse_preference {
                                this.presentation = RailPresentation::Compact;
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(pending_target, external);
                        if this.auto_collapse_preference {
                            this.presentation = RailPresentation::Compact;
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
                        .h(px(item_height - 16.))
                        .rounded(px(2.))
                        .bg(rgb(theme.color_rgb("railActiveIcon"))),
                )
            });

        if reduce_motion {
            rail_item.into_any_element()
        } else {
            rail_item
                .with_animation(
                    ("app-rail-item-height", index),
                    Animation::new(Duration::from_millis(130))
                        .with_easing(|progress| 1.0 - (1.0 - progress).powi(3)),
                    move |item, progress| {
                        let height = if expanded {
                            44.0 + 14.0 * progress
                        } else {
                            58.0 - 14.0 * progress
                        };
                        item.h(px(height))
                    },
                )
                .into_any_element()
        }
    }

    #[cfg(target_os = "linux")]
    fn account_profile_item(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let locale = self.locale;
        let initials = if self.account_initials.trim().is_empty() {
            "?".to_owned()
        } else {
            self.account_initials.clone()
        };
        let photo = self.account_image.clone();
        let presence = self.account_presence.clone();
        let show_presence = self.account_presence_visible;
        let rail_material = theme.color_rgb("appRailMaterial");
        let tooltip = tr(locale, "top-bar.accountTitle", "Conta Microsoft 365");

        div()
            .w_full()
            .h(px(44.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("rail-account-profile")
                    .role(gpui::Role::Button)
                    .tab_index(0)
                    .size(px(44.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.surface2)))
                    .when(self.account_menu_open, |button| {
                        button.bg(rgb(theme.surface2))
                    })
                    .child(
                        div()
                            .size(px(32.))
                            .relative()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(theme.surface2))
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(initials)
                            .when_some(photo, |avatar, photo| {
                                avatar.child(
                                    img(photo)
                                        .absolute()
                                        .inset_0()
                                        .size_full()
                                        .rounded_full()
                                        .object_fit(ObjectFit::Cover)
                                        .with_fallback(|| div().into_any_element()),
                                )
                            })
                            .when(show_presence, |avatar| {
                                avatar.child(
                                    div()
                                        .absolute()
                                        .right(px(-1.))
                                        .bottom(px(-1.))
                                        .size(px(12.))
                                        .rounded_full()
                                        .bg(rgb(rail_material))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(avatar_presence_badge(
                                            theme,
                                            &presence,
                                            PresenceBadgeVariant::AppRail,
                                            rail_material,
                                        )),
                                )
                            }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let intent = NavigationIntent::ProfileRequested;
                        this.last_intent = Some(intent);
                        if let Some(handler) = &this.intent_handler {
                            handler(intent);
                        }
                        cx.notify();
                    }))
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, tooltip.clone()))
                            .into()
                    }),
            )
    }
}

fn presentation_after_navigation(
    current: RailPresentation,
    auto_collapse: bool,
) -> RailPresentation {
    if auto_collapse {
        RailPresentation::Compact
    } else {
        current
    }
}

fn labels_visible(show_labels: bool, expanded: bool) -> bool {
    show_labels && expanded
}

#[cfg(test)]
mod appearance_preference_tests {
    use super::{RailPresentation, labels_visible, presentation_after_navigation};

    #[test]
    fn labels_and_auto_collapse_cover_every_rail_state() {
        for show_labels in [false, true] {
            for auto_collapse in [false, true] {
                for current in [RailPresentation::Compact, RailPresentation::Expanded] {
                    assert_eq!(
                        labels_visible(show_labels, current == RailPresentation::Expanded),
                        show_labels && current == RailPresentation::Expanded
                    );
                    let after_navigation = presentation_after_navigation(current, auto_collapse);
                    assert_eq!(
                        after_navigation,
                        if auto_collapse {
                            RailPresentation::Compact
                        } else {
                            current
                        }
                    );
                }
            }
        }
    }
}

impl Render for AppRailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.app_rail");
        let theme = self.theme;
        let rail_width = crate::ui::windowing::app_rail_width(window);
        div()
            .w(rail_width)
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(6.))
            .pb(px(10.))
            // Keep the same top inset while removing the presentation chevron.
            // The rail starts with compact icons by default; labels remain an
            // explicit choice in Appearance settings.
            .child(div().w(px(38.)).h(px(28.)).flex_none())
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
                rail_tool_button("apps-button", "Apps24Regular", theme, false)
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
                let selected =
                    self.selection_visible && self.current_page == NavigationTarget::Settings;
                rail_tool_button("rail-settings", icon, theme, selected)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(NavigationTarget::Settings, false);
                        cx.notify();
                    }))
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, settings_label.clone()))
                            .into()
                    })
            })
            .when(cfg!(target_os = "linux"), |rail| {
                #[cfg(target_os = "linux")]
                {
                    rail.child(self.account_profile_item(cx))
                }
                #[cfg(not(target_os = "linux"))]
                {
                    rail
                }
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

#[cfg(target_os = "linux")]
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

fn rail_tool_button(
    id: &'static str,
    icon: &'static str,
    theme: Theme,
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    let icon_color = theme.color_rgb(if selected {
        "railActiveIcon"
    } else {
        "railInactiveIcon"
    });
    div()
        .id(id)
        .tab_index(0)
        .flex_none()
        .w_full()
        .h(px(44.))
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .focus_visible(|style| {
            style
                .border_2()
                .rounded(px(6.))
                .border_color(rgb(theme.brand))
        })
        .child(
            div()
                .absolute()
                .left(px(5.))
                .right(px(5.))
                .top_0()
                .bottom_0()
                .group("rail-tool-hit")
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    div()
                        .absolute()
                        .left(px(1.))
                        .right(px(1.))
                        .top_0()
                        .bottom_0()
                        .rounded(px(6.))
                        .group_hover("rail-tool-hit", |style| style.bg(rgb(theme.surface2))),
                )
                .child(tinted_fluent_icon(icon, icon_color, 24.)),
        )
}
