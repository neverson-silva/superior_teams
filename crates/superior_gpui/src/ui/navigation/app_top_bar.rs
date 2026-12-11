use gpui::{
    Context, CursorStyle, Entity, FocusHandle, ImageSource, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Render, Subscription, Window, div, img,
    prelude::*, px, rgb,
};
use std::rc::Rc;

use crate::ui::{
    assets::fluent_icon,
    chat::{avatar_image_source, avatar_presence_badge},
    i18n::{Locale, tr},
    shared::StyledToolTip,
    teams::TeamTextField,
    theme::{Theme, ThemeVariant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopBarIntent {
    SearchFocused,
    SearchChanged {
        query: String,
        field_focused: bool,
    },
    SearchAccepted(String),
    SearchDismissed,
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
    pub search_text: String,
    pub current_user_initials: String,
    pub current_user_name: String,
    current_user_photo: String,
    current_user_image: Option<ImageSource>,
    pub current_user_presence: String,
    pub show_presence: bool,
    pub uses_client_side_fallback: bool,
    pub hide_bottom_border: bool,
    pub mac_titlebar_double_click_action: String,
    pub last_intent: Option<TopBarIntent>,
    intent_handler: Option<Rc<dyn Fn(TopBarIntent)>>,
    search_field: Entity<TeamTextField>,
    search_focus: FocusHandle,
    search_focus_subscriptions: Option<[Subscription; 2]>,
    search_focused: bool,
    drag_press_position: Option<Point<Pixels>>,
    titlebar_drag_started: bool,
}

impl AppTopBarView {
    pub fn new(cx: &mut Context<Self>, theme: Theme, locale: Locale) -> Self {
        let weak_self = cx.entity().downgrade();
        let search_field = cx.new(|field_cx| {
            let weak = weak_self.clone();
            let submit_weak = weak_self.clone();
            let cancel_weak = weak_self;
            TeamTextField::new(
                field_cx,
                theme,
                locale,
                "search.flyout.search",
                "Pesquisar",
                "",
                None,
                28.,
                theme.color("searchInputBackground"),
                theme.color_rgb("divider"),
                true,
                move |text, app| {
                    if let Some(view) = weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            if this.search_text != text {
                                this.search_text = text.clone();
                                this.emit_intent(TopBarIntent::SearchChanged {
                                    query: text,
                                    field_focused: this.search_focused,
                                });
                                cx.notify();
                            }
                        });
                    }
                },
            )
            .with_id("global-search-field")
            .with_font_size(13.)
            .with_line_height(16.)
            .without_chrome()
            .with_horizontal_insets(10., 6.)
            .with_tab_stop(true)
            .with_submit_handler(move |app| {
                if let Some(view) = submit_weak.upgrade() {
                    let _ = view.update(app, |this, cx| {
                        if !this.search_text.trim().is_empty() {
                            this.emit_intent(TopBarIntent::SearchAccepted(
                                this.search_text.clone(),
                            ));
                            cx.notify();
                        }
                    });
                }
            })
            .with_cancel_handler(move |app| {
                if let Some(view) = cancel_weak.upgrade() {
                    let _ = view.update(app, |this, cx| {
                        this.emit_intent(TopBarIntent::SearchDismissed);
                        cx.notify();
                    });
                }
            })
        });
        let search_focus = search_field.read(cx).focus_handle();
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
            search_text: String::new(),
            current_user_initials: "?".to_owned(),
            current_user_name: String::new(),
            current_user_photo: String::new(),
            current_user_image: None,
            current_user_presence: "unknown".to_owned(),
            show_presence: false,
            uses_client_side_fallback: false,
            hide_bottom_border: cfg!(target_os = "macos"),
            mac_titlebar_double_click_action: "maximize".to_owned(),
            last_intent: None,
            intent_handler: None,
            search_field,
            search_focus,
            search_focus_subscriptions: None,
            search_focused: false,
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

    pub fn set_search_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.search_field
            .update(cx, |field, cx| field.set_text(text.clone(), cx));
        self.search_text = text;
        self.emit_intent(TopBarIntent::SearchChanged {
            query: self.search_text.clone(),
            field_focused: self.search_focused,
        });
        cx.notify();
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

    pub fn set_chrome_fallback(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.uses_client_side_fallback = enabled;
        cx.notify();
    }

    pub fn set_hide_bottom_border(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hide_bottom_border = hidden;
        cx.notify();
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_focus.focus(window, cx);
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

    fn blur_search_on_escape(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            window.blur(cx);
        }
    }

    fn search_focus_entered(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.search_focused = true;
        self.emit_intent(TopBarIntent::SearchFocused);
        cx.notify();
    }

    fn sync_search_field(&mut self, cx: &mut Context<Self>) {
        let text = self.search_text.clone();
        let theme = self.theme;
        let locale = self.locale;
        self.search_field.update(cx, |field, cx| {
            field.set_text(text, cx);
            field.set_theme_locale(theme, locale, cx);
        });
    }

    fn ensure_search_focus_subscription(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_focus_subscriptions.is_none() {
            self.search_focus_subscriptions = Some([
                cx.on_focus(&self.search_focus, window, Self::search_focus_entered),
                cx.on_blur(&self.search_focus, window, |view, _, _| {
                    view.search_focused = false;
                }),
            ]);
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

    fn titlebar_drag_region(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .h_full()
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::titlebar_mouse_down))
            .on_mouse_move(cx.listener(Self::titlebar_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
    }
}

impl Render for AppTopBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_search_field(cx);
        self.ensure_search_focus_subscription(window, cx);
        let theme = self.theme;
        let window_width = window.viewport_size().width / px(1.);
        let search_width = (window_width - 540.0).clamp(320.0, 620.0);
        let rail_material = theme.color_rgb("appRailMaterial");
        let divider = theme.color_rgb("divider");
        let bottom_line = theme.line;
        let search_surface = theme.color("searchInputBackground");
        let profile_background = theme.color_rgb("topProfileBackground");
        let platform_key = if cfg!(target_os = "macos") {
            "⌘ E".into()
        } else {
            tr(self.locale, "top-bar.shortcut", "Ctrl E")
        };
        let maximize_label = tr(self.locale, "top-bar.maximize", "Maximizar");
        let minimize_label = tr(self.locale, "top-bar.minimize", "Minimizar");
        let close_label = tr(self.locale, "top-bar.close", "Fechar");
        let initials = if self.current_user_initials.trim().is_empty() {
            "?".to_owned()
        } else {
            self.current_user_initials.clone()
        };
        // Qt `RowLayout { spacing: 0 }` with symmetric fill columns and no
        // outer padding (`AppTopBar.qml:89-92`); the bottom hairline uses
        // `theme.line` and is hidden on macOS (`AppTopBar.qml:43-50`).
        div()
            .w_full()
            .h(px(44.))
            .flex()
            .items_center()
            .bg(rgb(rail_material))
            .when(!self.hide_bottom_border, |this| {
                this.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .w_full()
                        .h(px(1.))
                        .bg(rgb(bottom_line)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    // Qt back/forward `RowLayout { spacing: 1 }` (`AppTopBar.qml:98-102`).
                    .gap(px(1.))
                    .child(self.titlebar_drag_region(cx))
                    .child(
                        div()
                            // Qt `enabled: false` (`AppTopBar.qml:104-115`): a
                            // disabled control receives no hover, so its
                            // `ToolTip.visible: hovered` never shows.
                            .id("navigation-back")
                            .size(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(super::basic_tool_button_background(theme))
                            .child(fluent_icon("ChevronLeft20Regular", icon_tone(theme), 18.0)),
                    )
                    .child(
                        div()
                            .id("navigation-forward")
                            .size(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(super::basic_tool_button_background(theme))
                            .child(fluent_icon("ChevronRight20Regular", icon_tone(theme), 18.0)),
                    ),
            )
            .child(
                div()
                    .id("global-search")
                    .flex_none()
                    .w(px(search_width))
                    .max_w(px(620.))
                    // Qt `Layout.leftMargin/rightMargin: 4` (`AppTopBar.qml:134-135`).
                    .mx(px(4.))
                    .h(px(32.))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .bg(search_surface)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(divider)),
                    )
                    .on_key_down(cx.listener(Self::blur_search_on_escape))
                    .child(fluent_icon("SearchRegular", icon_tone(theme), 18.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(self.search_field.clone()),
                    )
                    .when(window_width > 680.0, |this| {
                        this.child(
                            div()
                                .flex_none()
                                // Qt `font.pixelSize: 11` (`AppTopBar.qml:165-170`).
                                .text_size(px(11.))
                                .line_height(px(13.))
                                .text_color(theme.color("muted2"))
                                .child(platform_key),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    // Qt `spacing: 4; anchors.rightMargin: 10` (`AppTopBar.qml:178-184`).
                    .gap(px(4.))
                    .pr(px(10.))
                    .child(self.titlebar_drag_region(cx))
                    .child(
                        div()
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
                            .text_color(rgb(0xffffff))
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
                                        10.,
                                        rail_material,
                                    )
                                    .absolute()
                                    .right_0()
                                    .bottom_0(),
                                )
                            }),
                    )
                    .when(self.uses_client_side_fallback, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .id("window-minimize")
                                        .w(px(40.))
                                        .h(px(44.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(Self::minimize))
                                        .tooltip(move |_, cx| {
                                            cx.new(|_| {
                                                StyledToolTip::new(theme, minimize_label.clone())
                                            })
                                            .into()
                                        })
                                        .child(fluent_icon(
                                            "SubtractRegular",
                                            icon_tone(theme),
                                            16.0,
                                        )),
                                )
                                .child(
                                    div()
                                        .id("window-size-toggle")
                                        .w(px(40.))
                                        .h(px(44.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(Self::toggle_size))
                                        .tooltip(move |_, cx| {
                                            cx.new(|_| {
                                                StyledToolTip::new(theme, maximize_label.clone())
                                            })
                                            .into()
                                        })
                                        .child(fluent_icon(
                                            "MaximizeRegular",
                                            icon_tone(theme),
                                            14.0,
                                        )),
                                )
                                .child(
                                    div()
                                        .id("window-close")
                                        .w(px(40.))
                                        .h(px(44.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(Self::close))
                                        .tooltip(move |_, cx| {
                                            cx.new(|_| {
                                                StyledToolTip::new(theme, close_label.clone())
                                            })
                                            .into()
                                        })
                                        .child(fluent_icon(
                                            "DismissRegular",
                                            icon_tone(theme),
                                            16.0,
                                        )),
                                ),
                        )
                    }),
            )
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
