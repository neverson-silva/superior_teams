use gpui::{
    Anchor, Animation, AnimationExt, Bounds, Context, CursorStyle, FocusHandle, ImageSource,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Render,
    Window, anchored, deferred, div, img, point, prelude::*, px, rgb,
};
use std::{rc::Rc, time::Duration};

use crate::ui::{
    assets::fluent_icon,
    chat::{PresenceBadgeVariant, avatar_image_source, avatar_presence_badge},
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::{Theme, ThemeVariant},
    windowing::{WindowControlIcon, window_control_icon, window_control_surface},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopBarIntent {
    CommanderRequested,
    CommanderPrefetchRequested,
    ProfileRequested,
    SettingsRequested,
    AboutRequested,
    WindowBoundsChanged {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        maximized: bool,
    },
    MinimizeWindow,
    ToggleWindowSize,
    CloseWindow,
}

pub struct AppTopBarView {
    pub theme: Theme,
    pub locale: Locale,
    pub current_user_initials: String,
    pub current_user_name: String,
    current_user_photo: String,
    current_user_image: Option<ImageSource>,
    pub current_user_presence: String,
    pub show_presence: bool,
    pub hide_bottom_border: bool,
    pub mac_titlebar_double_click_action: String,
    pub last_intent: Option<TopBarIntent>,
    intent_handler: Option<Rc<dyn Fn(TopBarIntent)>>,
    commander_trigger_focus: FocusHandle,
    commander_trigger_hovered: bool,
    commander_trigger_bounds: Option<Bounds<Pixels>>,
    drag_press_position: Option<Point<Pixels>>,
    titlebar_drag_started: bool,
}

impl AppTopBarView {
    pub fn new(
        cx: &mut Context<Self>,
        theme: Theme,
        locale: Locale,
        commander_trigger_focus: FocusHandle,
    ) -> Self {
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
        #[cfg(target_os = "macos")]
        cx.spawn(async move |view, cx: &mut gpui::AsyncApp| {
            let action = cx
                .background_executor()
                .spawn(async { mac_titlebar_double_click_action() })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.set_mac_titlebar_double_click_action(action, cx)
            });
        })
        .detach();
        Self {
            theme,
            locale,
            current_user_initials: "?".to_owned(),
            current_user_name: String::new(),
            current_user_photo: String::new(),
            current_user_image: None,
            current_user_presence: "unknown".to_owned(),
            show_presence: false,
            hide_bottom_border: cfg!(target_os = "macos"),
            mac_titlebar_double_click_action: "maximize".to_owned(),
            last_intent: None,
            intent_handler: None,
            commander_trigger_focus,
            commander_trigger_hovered: false,
            commander_trigger_bounds: None,
            drag_press_position: None,
            titlebar_drag_started: false,
        }
    }

    pub fn with_intent_handler(mut self, handler: impl Fn(TopBarIntent) + 'static) -> Self {
        self.intent_handler = Some(Rc::new(handler));
        self
    }

    pub fn set_intent_handler(&mut self, handler: impl Fn(TopBarIntent) + 'static) {
        self.intent_handler = Some(Rc::new(handler));
    }

    pub fn set_user(&mut self, name: String, presence: String, cx: &mut Context<Self>) {
        self.current_user_initials = account_initials(&name);
        self.current_user_name = name;
        self.current_user_presence = presence;
        self.show_presence = true;
        cx.notify();
    }

    pub fn set_presence_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.show_presence == visible {
            return;
        }
        self.show_presence = visible;
        cx.notify();
    }

    pub fn set_presence_state(&mut self, presence: String, cx: &mut Context<Self>) {
        if self.current_user_presence == presence {
            return;
        }
        self.current_user_presence = presence;
        cx.notify();
    }

    pub fn set_user_photo(&mut self, photo: &str, cx: &mut Context<Self>) {
        if self.current_user_photo == photo {
            return;
        }
        self.current_user_image = avatar_image_source(photo);
        self.current_user_photo = photo.to_owned();
        cx.notify();
    }

    pub fn set_mac_titlebar_double_click_action(&mut self, action: String, cx: &mut Context<Self>) {
        self.mac_titlebar_double_click_action = action;
        cx.notify();
    }

    pub fn set_hide_bottom_border(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hide_bottom_border = hidden;
        cx.notify();
    }

    pub fn take_intent(&mut self) -> Option<TopBarIntent> {
        self.last_intent.take()
    }

    fn emit_intent(&mut self, intent: TopBarIntent) {
        self.last_intent = Some(intent.clone());
        if let Some(handler) = &self.intent_handler {
            handler(intent);
        }
    }

    fn request_commander(
        &mut self,
        _: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.commander_trigger_focus, cx);
        self.emit_intent(TopBarIntent::CommanderRequested);
        cx.notify();
    }

    fn activate_commander_from_keyboard(
        &mut self,
        event: &gpui::KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event.keystroke.key.as_str(), "enter" | "return" | "space") {
            self.emit_intent(TopBarIntent::CommanderRequested);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn commander_trigger_hovered(
        &mut self,
        hovered: &bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.commander_trigger_hovered != *hovered {
            let entered = *hovered;
            self.commander_trigger_hovered = *hovered;
            if entered {
                self.emit_intent(TopBarIntent::CommanderPrefetchRequested);
            }
            cx.notify();
        }
    }

    fn profile(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.emit_intent(TopBarIntent::ProfileRequested);
        cx.notify();
    }

    fn emit_window_bounds(&mut self, window: &Window) {
        let bounds = window.bounds();
        self.emit_intent(TopBarIntent::WindowBoundsChanged {
            x: (bounds.origin.x / px(1.)).round() as i32,
            y: (bounds.origin.y / px(1.)).round() as i32,
            width: (bounds.size.width / px(1.)).round() as i32,
            height: (bounds.size.height / px(1.)).round() as i32,
            maximized: window.is_maximized(),
        });
    }

    fn toggle_size(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.zoom_window();
        self.emit_window_bounds(window);
        self.emit_intent(TopBarIntent::ToggleWindowSize);
        cx.notify();
    }

    fn minimize(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        tracing::info!(target: "superior_teams::window", event = "main_window_minimize_button");
        window.minimize_window();
        self.emit_intent(TopBarIntent::MinimizeWindow);
        cx.notify();
    }

    fn close(&mut self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.emit_intent(TopBarIntent::CloseWindow);
        cx.notify();
    }

    fn titlebar_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count > 1 {
            self.drag_press_position = None;
            self.titlebar_drag_started = false;
            if !cfg!(target_os = "macos") || self.mac_titlebar_double_click_action == "maximize" {
                window.zoom_window();
                self.emit_window_bounds(window);
                self.emit_intent(TopBarIntent::ToggleWindowSize);
            } else if self.mac_titlebar_double_click_action == "minimize" {
                window.minimize_window();
                self.emit_intent(TopBarIntent::MinimizeWindow);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        self.drag_press_position = Some(event.position);
        self.titlebar_drag_started = false;
    }

    fn titlebar_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        let Some(start) = self.drag_press_position else {
            return;
        };
        if !event.dragging() || self.titlebar_drag_started {
            return;
        }
        let dx = (event.position.x - start.x) / px(1.);
        let dy = (event.position.y - start.y) / px(1.);
        if (dx * dx + dy * dy).sqrt() >= 4.0 {
            self.titlebar_drag_started = true;
            window.start_window_move();
        }
    }

    fn titlebar_mouse_up(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.titlebar_drag_started {
            let bounds = window.bounds();
            self.emit_intent(TopBarIntent::WindowBoundsChanged {
                x: (bounds.origin.x / px(1.)).round() as i32,
                y: (bounds.origin.y / px(1.)).round() as i32,
                width: (bounds.size.width / px(1.)).round() as i32,
                height: (bounds.size.height / px(1.)).round() as i32,
                maximized: window.is_maximized(),
            });
        }
        self.drag_press_position = None;
        self.titlebar_drag_started = false;
        cx.notify();
    }

    fn titlebar_drag_region(&self, enabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex_1().h_full().when(enabled, |region| {
            region
                .cursor(CursorStyle::Arrow)
                .on_mouse_down(MouseButton::Left, cx.listener(Self::titlebar_mouse_down))
                .on_mouse_move(cx.listener(Self::titlebar_mouse_move))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
        })
    }
}

impl Render for AppTopBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.app_top_bar");
        let theme = self.theme;
        let client_titlebar = crate::ui::windowing::uses_client_titlebar(window);
        let custom_titlebar_layout = crate::ui::windowing::uses_custom_titlebar_layout(window);
        let rounded_application_shell =
            crate::ui::windowing::uses_rounded_application_shell(window);
        let drag_enabled = custom_titlebar_layout;
        let app_rail_width = crate::ui::windowing::app_rail_width(window) / px(1.);
        let titlebar_height = crate::ui::windowing::app_titlebar_height(window);
        let rail_material = theme.color_rgb("appRailMaterial");
        let bottom_line = theme.line;
        let profile_background = theme.color_rgb("topProfileBackground");
        let platform_key = if cfg!(target_os = "macos") {
            "⌘ E".into()
        } else {
            tr(self.locale, "top-bar.shortcut", "Ctrl E")
        };
        let maximize_label = tr(self.locale, "top-bar.maximize", "Maximizar");
        let minimize_label = tr(self.locale, "top-bar.minimize", "Minimizar");
        let close_label = tr(self.locale, "top-bar.close", "Fechar");
        let commander_accessibility_label =
            tr(self.locale, "top-bar.search", "Abrir pesquisa global");
        let commander_tooltip = format!("{} ({})", commander_accessibility_label, platform_key);
        let trigger_focus = self.commander_trigger_focus.clone();
        let window_is_maximized = window.is_maximized();
        let window_size_icon = if window_is_maximized {
            WindowControlIcon::Restore
        } else {
            WindowControlIcon::Maximize
        };
        let window_size_label = if window_is_maximized {
            tr(self.locale, "meeting.windowRestore", "Restaurar janela")
        } else {
            maximize_label
        };
        let initials = if self.current_user_initials.trim().is_empty() {
            "?".to_owned()
        } else {
            self.current_user_initials.clone()
        };
        let profile_button = div()
            .id("current-user-profile")
            .size(px(28.))
            .relative()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(profile_background))
            .flex_none()
            .text_size(px(10.))
            .line_height(px(12.))
            // Qt `font.bold: true` and no tooltip (`AppTopBar.qml:186-232`).
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(rgb(theme.color_rgb("textOnAccent")))
            .cursor_pointer()
            .on_click(cx.listener(Self::profile))
            .child(initials)
            .when_some(self.current_user_image.clone(), |this, photo| {
                this.child(
                    img(photo)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(|| div().into_any_element()),
                )
            })
            .when(self.show_presence, |this| {
                this.child(
                    avatar_presence_badge(
                        theme,
                        &self.current_user_presence,
                        PresenceBadgeVariant::TopBar,
                        rail_material,
                    )
                    .absolute()
                    .right_0()
                    .bottom_0(),
                )
            });
        let commander_trigger_hovered = self.commander_trigger_hovered;
        let commander_view = cx.entity().downgrade();
        let commander_trigger = div()
            .size(px(40.))
            .flex_none()
            .relative()
            .on_children_prepainted(move |children, _, app| {
                let Some(bounds) = children.first().copied() else {
                    return;
                };
                if let Some(view) = commander_view.upgrade() {
                    view.update(app, |this, cx| {
                        if this.commander_trigger_bounds != Some(bounds) {
                            this.commander_trigger_bounds = Some(bounds);
                            cx.notify();
                        }
                    });
                }
            })
            .child(
                div()
                    .id("global-commander-trigger")
                    .role(gpui::Role::Button)
                    .aria_label(commander_accessibility_label)
                    .aria_keyshortcuts(if cfg!(target_os = "macos") {
                        "Meta+E"
                    } else {
                        "Control+E"
                    })
                    .accessibility_id("global-commander-trigger")
                    .track_focus(&trigger_focus)
                    .focusable()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.color("surface2")))
                    .focus_visible(|style| {
                        style
                            .border_1()
                            .border_color(rgb(theme.color_rgb("brandBright")))
                    })
                    .on_click(cx.listener(Self::request_commander))
                    .on_key_down(cx.listener(Self::activate_commander_from_keyboard))
                    .on_hover(cx.listener(Self::commander_trigger_hovered))
                    .child(fluent_icon("SearchRegular", icon_tone(theme), 19.))
                    .with_animation(
                        (
                            "global-commander-trigger",
                            u32::from(self.commander_trigger_hovered),
                        ),
                        Animation::new(Duration::from_millis(120))
                            .with_easing(|progress| 1.0 - (1.0 - progress).powi(3)),
                        move |element, progress| {
                            element.opacity(if commander_trigger_hovered {
                                0.94 + 0.06 * progress
                            } else {
                                1.0 - 0.06 * progress
                            })
                        },
                    ),
            );
        let commander_tooltip_element = if commander_trigger_hovered {
            self.commander_trigger_bounds.map(|bounds| {
                deferred(
                    anchored()
                        .attach(bounds, Anchor::BottomCenter)
                        .anchor(Anchor::TopCenter)
                        .offset(point(px(0.), px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(cx.new(|_| StyledToolTip::new(theme, commander_tooltip))),
                )
                .priority(50)
                .into_any_element()
            })
        } else {
            None
        };
        let right_titlebar = div()
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .justify_end()
            // Qt `spacing: 4; anchors.rightMargin: 10` (`AppTopBar.qml:178-184`).
            .gap(px(4.))
            .pr(px(10.))
            .child(self.titlebar_drag_region(drag_enabled, cx));
        let right_titlebar = if custom_titlebar_layout {
            if cfg!(target_os = "macos") {
                // macOS convention keeps the account avatar at the trailing
                // edge, with global search beside it.
                right_titlebar
                    .child(commander_trigger)
                    .child(profile_button)
            } else {
                right_titlebar
                    .when(!cfg!(target_os = "linux"), |right| {
                        right.child(profile_button)
                    })
                    .child(commander_trigger)
            }
        } else {
            right_titlebar.when(!cfg!(target_os = "linux"), |right| {
                right.child(profile_button)
            })
        };
        // The bottom hairline uses `theme.line` and is hidden on macOS.
        div()
            .w_full()
            .h(titlebar_height)
            .flex()
            .items_center()
            .when(!self.hide_bottom_border, |this| {
                let divider = div().absolute().bottom_0().h(px(1.)).bg(rgb(bottom_line));
                this.child(if rounded_application_shell {
                    divider.left(px(app_rail_width)).right(px(0.))
                } else {
                    divider.w_full()
                })
            })
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(self.titlebar_drag_region(drag_enabled, cx)),
            )
            .child(right_titlebar.when(client_titlebar, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(if cfg!(target_os = "linux") { 8. } else { 2. }))
                        .child(
                            window_control_surface(theme, div().w(px(40.)).h(titlebar_height))
                                .id("window-minimize")
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(Self::minimize))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| StyledToolTip::new(theme, minimize_label.clone()))
                                        .into()
                                })
                                .child(window_control_icon(
                                    WindowControlIcon::Minimize,
                                    theme,
                                    icon_tone(theme),
                                )),
                        )
                        .child(
                            window_control_surface(theme, div().w(px(40.)).h(titlebar_height))
                                .id("window-size-toggle")
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(Self::toggle_size))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| StyledToolTip::new(theme, window_size_label.clone()))
                                        .into()
                                })
                                .child(window_control_icon(
                                    window_size_icon,
                                    theme,
                                    icon_tone(theme),
                                )),
                        )
                        .child(
                            window_control_surface(theme, div().w(px(40.)).h(titlebar_height))
                                .id("window-close")
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(Self::close))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| StyledToolTip::new(theme, close_label.clone()))
                                        .into()
                                })
                                .child(window_control_icon(
                                    WindowControlIcon::Close,
                                    theme,
                                    icon_tone(theme),
                                )),
                        ),
                )
            }))
            .when_some(commander_tooltip_element, |this, tooltip| {
                this.child(tooltip)
            })
            .relative()
    }
}

fn icon_tone(theme: Theme) -> &'static str {
    if theme.variant == ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    }
}

fn account_initials(name: &str) -> String {
    let mut words = name.split_whitespace();
    let Some(first) = words.next() else {
        return "?".into();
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

#[cfg(target_os = "macos")]
pub(crate) fn mac_titlebar_double_click_action() -> String {
    let output = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleActionOnDoubleClick"])
        .output();
    let output = output.ok().filter(|output| output.status.success());
    match output
        .as_ref()
        .map(|output| String::from_utf8_lossy(&output.stdout))
    {
        Some(action) if action.trim().eq_ignore_ascii_case("minimize") => "minimize".into(),
        Some(action) if action.trim().eq_ignore_ascii_case("none") => "none".into(),
        _ => "maximize".into(),
    }
}
