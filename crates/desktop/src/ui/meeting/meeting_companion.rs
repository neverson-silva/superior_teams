use crate::ui::{
    assets::{phone_desktop_icon, tv_arrow_right_icon},
    chat::avatar_image_source,
    i18n::{Locale, localize_backend_text, tr},
    theme::Theme,
    windowing::{client_window_controls, uses_client_titlebar},
};
use gpui::{
    Context, CursorStyle, FocusHandle, Focusable, FontWeight, ImageSource, InteractiveElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels,
    Point, Render, Window, div, img, prelude::*, px, rgb,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeetingCompanionAction {
    SelectAddDevice,
    SelectTransferDevice,
    Cancel,
}

pub struct MeetingCompanionSelection {
    pub theme: Theme,
    pub locale: Locale,
    pub meeting_title: String,
    pub is_meeting: bool,
    authenticated_user_name: String,
    authenticated_user_image: Option<ImageSource>,
    selected_index: usize,
    pub joining: bool,
    pub join_issue: String,
    focus_handle: Option<FocusHandle>,
    drag_press_position: Option<Point<Pixels>>,
    titlebar_drag_started: bool,
    mac_titlebar_double_click_action: String,
    action_handler: Option<Rc<dyn Fn(MeetingCompanionAction)>>,
}

impl MeetingCompanionSelection {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            meeting_title: String::new(),
            is_meeting: true,
            authenticated_user_name: String::new(),
            authenticated_user_image: None,
            selected_index: 0,
            joining: false,
            join_issue: String::new(),
            focus_handle: None,
            drag_press_position: None,
            titlebar_drag_started: false,
            mac_titlebar_double_click_action: "maximize".to_owned(),
            action_handler: None,
        }
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(MeetingCompanionAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn set_mac_titlebar_double_click_action(&mut self, action: String, cx: &mut Context<Self>) {
        self.mac_titlebar_double_click_action = action;
        cx.notify();
    }

    pub fn set_authenticated_user(
        &mut self,
        display_name: String,
        photo_source: &str,
        cx: &mut Context<Self>,
    ) {
        self.authenticated_user_name = display_name;
        self.authenticated_user_image = avatar_image_source(photo_source);
        cx.notify();
    }

    pub fn set_call_data(&mut self, title: String, is_meeting: bool) {
        self.meeting_title = title;
        self.is_meeting = is_meeting;
        self.selected_index = 0;
        self.joining = false;
        self.join_issue.clear();
    }

    pub fn set_join_status(&mut self, joining: bool, issue: impl Into<String>) {
        self.joining = joining;
        self.join_issue = if joining { String::new() } else { issue.into() };
    }

    fn dispatch(&self, action: MeetingCompanionAction, cx: &mut Context<Self>) {
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
        cx.notify();
    }

    fn activate_option(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.joining {
            return;
        }
        self.selected_index = index;
        self.joining = true;
        self.join_issue.clear();
        let action = if index == 0 {
            MeetingCompanionAction::SelectAddDevice
        } else {
            MeetingCompanionAction::SelectTransferDevice
        };
        self.dispatch(action, cx);
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" | "down" | "tab" => {
                self.selected_index = if self.selected_index == 0 { 1 } else { 0 };
                cx.notify();
            }
            "enter" | "space" => {
                self.activate_option(self.selected_index, cx);
            }
            "escape" => {
                self.dispatch(MeetingCompanionAction::Cancel, cx);
            }
            _ => {}
        }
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
            } else if self.mac_titlebar_double_click_action == "minimize" {
                window.minimize_window();
            }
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

    fn titlebar_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.drag_press_position = None;
        self.titlebar_drag_started = false;
        cx.notify();
    }

    fn render_option_card(
        &self,
        index: usize,
        title: gpui::SharedString,
        description: gpui::SharedString,
        icon: gpui::AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme;
        let selected = self.selected_index == index;
        let card_bg = theme.color_rgb(if selected {
            "surface2"
        } else {
            "meetingPrejoinPanelBackground"
        });
        let hover_bg = theme.color_rgb("surface3");
        let border_color = if selected {
            theme.color_rgb("focusOutline")
        } else {
            theme.color_rgb("line")
        };
        let desc_color = theme.color_rgb("muted");

        div()
            .id(("companion-option-card", index))
            .w_full()
            .px(px(18.))
            .py(px(16.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(border_color))
            .bg(rgb(card_bg))
            .flex()
            .items_center()
            .gap(px(16.))
            .when(self.joining, |el| el.opacity(0.65))
            .when(!self.joining, |el| {
                el.cursor_pointer()
                    .hover(|style| style.bg(rgb(hover_bg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.selected_index = index;
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.activate_option(index, cx);
                        }),
                    )
            })
            .child(
                div()
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.text))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(desc_color))
                            .child(description),
                    ),
            )
            .into_any_element()
    }
}

impl Focusable for MeetingCompanionSelection {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle
            .clone()
            .expect("companion selection focus handle should be initialized")
    }
}

impl Render for MeetingCompanionSelection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.meeting.meeting_companion.MeetingCompanionSelection",
        );
        let theme = self.theme;
        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let initials = user_initials(&self.authenticated_user_name);

        let avatar = if let Some(source) = self.authenticated_user_image.clone() {
            div()
                .size(px(28.))
                .rounded_full()
                .overflow_hidden()
                .border_1()
                .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                .child(img(source).size_full().object_fit(ObjectFit::Cover))
                .into_any_element()
        } else {
            div()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(rgb(theme.color_rgb("meetingPrejoinBorder")))
                .bg(rgb(theme.color_rgb("topProfileBackground")))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.color_rgb("textOnAccent")))
                .child(initials)
                .into_any_element()
        };

        let window_title = if self.meeting_title.trim().is_empty() {
            tr(self.locale, "meeting.windowTitle", "Ingresso na reunião").to_string()
        } else {
            format!(
                "{} | {}",
                tr(self.locale, "meeting.windowTitle", "Ingresso na reunião"),
                self.meeting_title
            )
        };

        let drag_region = div()
            .h_full()
            .flex_grow(1.)
            .flex()
            .items_center()
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::titlebar_mouse_down))
            .on_mouse_move(cx.listener(Self::titlebar_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::titlebar_mouse_up))
            .child(
                div()
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_ellipsis()
                    .child(window_title),
            );

        let add_title = tr(
            self.locale,
            "meeting.companionAddDeviceTitle",
            "Adicionar este dispositivo",
        );
        let add_desc = if self.is_meeting {
            tr(
                self.locale,
                "meeting.companionAddDeviceDescMeeting",
                "Ingresse sem áudio neste dispositivo e mantenha seus outros dispositivos na reunião.",
            )
        } else {
            tr(
                self.locale,
                "meeting.companionAddDeviceDescCall",
                "Ingresse sem áudio neste dispositivo e mantenha seus outros dispositivos na chamada.",
            )
        };
        let transfer_title = tr(
            self.locale,
            "meeting.companionTransferDeviceTitle",
            "Transferir para este dispositivo",
        );
        let transfer_desc = if self.is_meeting {
            tr(
                self.locale,
                "meeting.companionTransferDeviceDescMeeting",
                "Ingresse com áudio neste dispositivo e deixe a reunião ativada nos seus outros dispositivos automaticamente.",
            )
        } else {
            tr(
                self.locale,
                "meeting.companionTransferDeviceDescCall",
                "Ingresse com áudio neste dispositivo e deixe a chamada ativada nos seus outros dispositivos automaticamente.",
            )
        };

        let icon_color = theme.color_rgb("appText");
        let client_titlebar = cfg!(target_os = "linux") && uses_client_titlebar(window);

        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .track_focus(&focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .font(crate::ui::theme::application_ui_font())
            .bg(rgb(theme.color_rgb("meetingPrejoinWindowBackground")))
            .text_color(rgb(theme.text))
            .when(!cfg!(target_os = "linux") || client_titlebar, |root| {
                root.child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(42.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(if cfg!(target_os = "macos") {
                            px(76.)
                        } else {
                            px(16.)
                        })
                        .pr(px(12.))
                        .bg(rgb(theme.color_rgb("meetingPrejoinTitlebarBackground")))
                        .child(drag_region)
                        .child(avatar)
                        .when(client_titlebar, |bar| {
                            bar.child(client_window_controls(
                                theme,
                                self.locale,
                                window,
                                cx.listener(|this, _, _, cx| {
                                    this.dispatch(MeetingCompanionAction::Cancel, cx)
                                }),
                            ))
                        }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .px(px(24.))
                    .pb(px(32.))
                    .child(
                        div()
                            .max_w(px(440.))
                            .text_center()
                            .text_size(px(20.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(tr(
                                self.locale,
                                "meeting.companionTitle",
                                "Como você deseja ingressar neste dispositivo?",
                            )),
                    )
                    .child(
                        div()
                            .mt(px(24.))
                            .w(px(396.))
                            .max_w_full()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(self.render_option_card(
                                0,
                                add_title,
                                add_desc,
                                phone_desktop_icon(icon_color, 24.),
                                cx,
                            ))
                            .child(self.render_option_card(
                                1,
                                transfer_title,
                                transfer_desc,
                                tv_arrow_right_icon(icon_color, 24.),
                                cx,
                            )),
                    )
                    .when(!self.join_issue.is_empty(), |el| {
                        el.child(
                            div()
                                .mt(px(14.))
                                .max_w(px(396.))
                                .text_center()
                                .text_size(px(12.))
                                .text_color(rgb(theme.danger))
                                .child(localize_backend_text(self.locale, &self.join_issue)),
                        )
                    }),
            )
    }
}

fn user_initials(name: &str) -> String {
    let initials: String = name
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect();
    if initials.is_empty() {
        "ST".to_owned()
    } else {
        initials.to_uppercase()
    }
}
