use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    theme::Theme,
};
use gpui::{
    Animation, AnimationExt, Context, FocusHandle, InteractiveElement, MouseButton, Pixels, Render,
    Window, div, prelude::*, px, rgb,
};
use std::{rc::Rc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CalendarSubmenu {
    None,
    Open,
    Forward,
    ShowAs,
    Categories,
    Delete,
}

#[derive(Clone, PartialEq, Eq)]
pub enum CalendarMenuAction {
    Print,
    OpenDetails,
    Join,
    ForwardEmail,
    ShowAs(String),
    Categorize(String),
    TogglePrivate(bool),
    Duplicate,
    SaveIcs,
    DeleteOccurrence,
    DeleteSeries,
    Dismiss,
}

pub struct CalendarEventContextMenu {
    pub theme: Theme,
    pub locale: Locale,
    pub event_title: String,
    pub event_id: String,
    pub series_master_id: String,
    pub repeat_rule: String,
    pub show_as: String,
    pub category: String,
    pub is_private: bool,
    pub has_join: bool,
    pub category_names: Vec<String>,
    pub submenu: CalendarSubmenu,
    pub submenu_row_y: Pixels,
    pub visible: bool,
    pub anchor_x: Pixels,
    pub anchor_y: Pixels,
    pub sidebar_anchor: bool,
    pub last_action: Option<CalendarMenuAction>,
    action_handler: Option<Rc<dyn Fn(CalendarMenuAction)>>,
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    was_visible: bool,
    needs_focus: bool,
    closing: bool,
    close_generation: u64,
}

impl Default for CalendarEventContextMenu {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            locale: Locale::PtBr,
            event_title: String::new(),
            event_id: String::new(),
            series_master_id: String::new(),
            repeat_rule: "none".into(),
            show_as: "busy".into(),
            category: String::new(),
            is_private: false,
            has_join: false,
            category_names: vec![
                "Vermelho".into(),
                "Laranja".into(),
                "Amarelo".into(),
                "Verde".into(),
                "Azul".into(),
                "Roxo".into(),
            ],
            submenu: CalendarSubmenu::None,
            submenu_row_y: px(0.),
            visible: false,
            anchor_x: px(260.),
            anchor_y: px(64.),
            sidebar_anchor: false,
            last_action: None,
            action_handler: None,
            focus_handle: None,
            previous_focus: None,
            was_visible: false,
            needs_focus: false,
            closing: false,
            close_generation: 0,
        }
    }
}

impl CalendarEventContextMenu {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            ..Self::default()
        }
    }
    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(CalendarMenuAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }
    pub fn set_action_handler(&mut self, handler: impl Fn(CalendarMenuAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn set_categories(&mut self, categories: Vec<String>) {
        self.category_names = categories;
    }

    pub fn open(&mut self, title: impl Into<String>, event_id: impl Into<String>) {
        self.event_title = title.into();
        self.event_id = event_id.into();
        self.visible = true;
        self.submenu = CalendarSubmenu::None;
        self.last_action = None;
        self.needs_focus = true;
        self.closing = false;
        self.close_generation = self.close_generation.wrapping_add(1);
    }

    pub fn open_at(
        &mut self,
        title: impl Into<String>,
        event_id: impl Into<String>,
        anchor_x: Pixels,
        anchor_y: Pixels,
    ) {
        self.open(title, event_id);
        self.anchor_x = anchor_x;
        self.anchor_y = anchor_y;
    }

    pub fn open_for_event(&mut self, event: &super::CalendarEvent) {
        self.open(event.title.clone(), event.event_id.clone());
        self.series_master_id = event.series_master_id.clone();
        self.repeat_rule = event.repeat_rule.clone();
        self.show_as = event.show_as.clone();
        self.category = event.category.clone();
        self.is_private = event.is_private;
        self.has_join = !event.join_url.is_empty();
    }

    pub fn dismiss_immediately(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.close_generation = self.close_generation.wrapping_add(1);
        self.visible = false;
        self.closing = false;
        self.needs_focus = false;
        self.submenu = CalendarSubmenu::None;
        cx.notify();
    }

    fn emit(&mut self, action: CalendarMenuAction, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
        self.submenu = CalendarSubmenu::None;
        self.begin_close(cx);
    }

    fn begin_close(&mut self, cx: &mut Context<Self>) {
        if self.closing || !self.visible {
            return;
        }
        self.closing = true;
        self.close_generation = self.close_generation.wrapping_add(1);
        let generation = self.close_generation;
        cx.spawn(
            async move |view: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.close_generation == generation {
                        this.visible = false;
                        this.closing = false;
                        cx.notify();
                    }
                });
            },
        )
        .detach();
        cx.notify();
    }

    fn hover_submenu(&mut self, submenu: CalendarSubmenu, row_y: Pixels, cx: &mut Context<Self>) {
        if self.submenu != submenu || self.submenu_row_y != row_y {
            self.submenu = submenu;
            self.submenu_row_y = row_y;
            cx.notify();
        }
    }
    fn menu_row(
        &self,
        id: impl Into<gpui::SharedString>,
        label: impl IntoElement,
        icon: &'static str,
        tone: &'static str,
        has_submenu: bool,
        selected: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let t = self.theme;
        div()
            .id(id.into())
            .w_full()
            .h(px(40.))
            .flex()
            .items_center()
            .gap(px(if icon.is_empty() { 0. } else { 12. }))
            .px(px(12.))
            .rounded(px(3.))
            .text_size(px(13.))
            .text_color(rgb(t.text))
            .bg(t.color("transparent"))
            .hover(|style| style.bg(t.color("surface3")))
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|style| style.border_2().border_color(rgb(t.brand_bright)))
            .child(if icon.is_empty() {
                div().w(px(0.)).into_any_element()
            } else {
                fluent_icon(icon, tone, 19.).into_any_element()
            })
            .child(label)
            .child(div().flex_grow(1.))
            .child(if has_submenu {
                fluent_icon("ChevronRightRegular", "muted", 16.).into_any_element()
            } else if selected {
                fluent_icon("CheckmarkRegular", "brand", 15.).into_any_element()
            } else {
                div().size_0().into_any_element()
            })
    }
}

impl Render for CalendarEventContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.calendar.calendar_event_context_menu.CalendarEventContextMenu",
        );
        let t = self.theme;
        if !self.visible {
            if self.was_visible {
                if let (Some(focus), Some(previous)) =
                    (&self.focus_handle, self.previous_focus.take())
                {
                    if focus.contains_focused(window, cx) {
                        window.focus(&previous, cx);
                    }
                }
                self.was_visible = false;
            }
            return div().size_0().into_any_element();
        }
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.needs_focus {
            if !focus.contains_focused(window, cx) {
                self.previous_focus = window.focused(cx);
            }
            window.focus(&focus, cx);
            self.needs_focus = false;
        }
        self.was_visible = true;
        let submenu = self.submenu;
        let is_series = self.repeat_rule != "none";
        let window_size = window.bounds().size;
        let page_origin_x = if window_size.width < px(900.) {
            px(56.)
        } else {
            px(66.)
        };
        let page_origin_y = px(45.);
        let page_width = window_size.width - page_origin_x;
        let page_height = window_size.height - page_origin_y;
        let main_width = px(258.);
        let margin = px(8.);
        // Keep the primary popup at its QML anchor; flip and clamp only the
        // separately anchored submenu when the window edge requires it.
        let left = page_origin_x
            + (self.anchor_x - page_origin_x)
                .max(margin)
                .min((page_width - main_width - margin).max(margin));
        let menu_height = px(388.);
        let top = page_origin_y
            + (self.anchor_y - page_origin_y)
                .max(margin)
                .min((page_height - menu_height - margin).max(margin));
        let submenu_width = px(230.);
        let submenu_item_count = match submenu {
            CalendarSubmenu::None => 0,
            CalendarSubmenu::Open | CalendarSubmenu::Delete => 2,
            CalendarSubmenu::Forward => 1,
            CalendarSubmenu::ShowAs => 5,
            CalendarSubmenu::Categories => self.category_names.len(),
        };
        let submenu_height = px((submenu_item_count as f32 * 40.) + 8.);
        let local_left = left - page_origin_x;
        let submenu_left = page_origin_x
            + if local_left + main_width + px(4.) + submenu_width <= page_width - margin {
                local_left + main_width + px(4.)
            } else {
                (local_left - submenu_width - px(4.)).max(margin)
            };
        let submenu_top = page_origin_y
            + ((top - page_origin_y + self.submenu_row_y)
                .max(margin)
                .min((page_height - submenu_height - margin).max(margin)));
        let subitems: Vec<(String, CalendarMenuAction)> = match submenu {
            CalendarSubmenu::None => Vec::new(),
            CalendarSubmenu::Open => vec![
                (
                    tr(self.locale, "calendar.eventPopover.open", "Detalhes").to_string(),
                    CalendarMenuAction::OpenDetails,
                ),
                (
                    tr(self.locale, "calendar.eventPopover.join", "Participar").to_string(),
                    CalendarMenuAction::Join,
                ),
            ],
            CalendarSubmenu::Forward => vec![(
                tr(self.locale, "calendar-menu.email", "Por e-mail").to_string(),
                CalendarMenuAction::ForwardEmail,
            )],
            CalendarSubmenu::ShowAs => vec![
                (
                    tr(self.locale, "calendar-menu.free", "Livre").to_string(),
                    CalendarMenuAction::ShowAs("free".into()),
                ),
                (
                    tr(
                        self.locale,
                        "calendar-menu.elsewhere",
                        "Trabalhando em outro lugar",
                    )
                    .to_string(),
                    CalendarMenuAction::ShowAs("workingElsewhere".into()),
                ),
                (
                    tr(self.locale, "calendar-menu.tentative", "Provisório").to_string(),
                    CalendarMenuAction::ShowAs("tentative".into()),
                ),
                (
                    tr(self.locale, "calendar-menu.busy", "Ocupado").to_string(),
                    CalendarMenuAction::ShowAs("busy".into()),
                ),
                (
                    tr(self.locale, "calendar-menu.oof", "Fora do escritório").to_string(),
                    CalendarMenuAction::ShowAs("outOfOffice".into()),
                ),
            ],
            CalendarSubmenu::Categories => self
                .category_names
                .iter()
                .cloned()
                .map(|name| (name.clone(), CalendarMenuAction::Categorize(name)))
                .collect(),
            CalendarSubmenu::Delete => vec![
                (
                    tr(
                        self.locale,
                        "calendar-menu.deleteOccurrence",
                        "Excluir ocorrência",
                    )
                    .to_string(),
                    CalendarMenuAction::DeleteOccurrence,
                ),
                (
                    tr(self.locale, "calendar-menu.deleteSeries", "Excluir série").to_string(),
                    CalendarMenuAction::DeleteSeries,
                ),
            ],
        };
        let menu = div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(t.color("hitTestTransparent"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.emit(CalendarMenuAction::Dismiss, cx)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(
                        div()
                            .w(px(258.))
                            .p(px(4.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(t.color_rgb("chatMenuBackground")))
                            .shadow(crate::ui::shared::floating_surface_shadow())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                self.menu_row(
                                    "calendar-event-context-print",
                                    tr(self.locale, "calendar-menu.print", "Imprimir"),
                                    "PrintRegular",
                                    "muted",
                                    false,
                                    false,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::None, px(0.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.emit(CalendarMenuAction::Print, cx),
                                )),
                            )
                            .child(div().h(px(1.)).my(px(4.)).bg(rgb(t.line)))
                            .child(
                                self.menu_row(
                                    "calendar-event-context-open",
                                    tr(self.locale, "calendar-menu.open", "Abrir"),
                                    "OpenRegular",
                                    "muted",
                                    true,
                                    submenu == CalendarSubmenu::Open,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::Open, px(52.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.submenu = if this.submenu == CalendarSubmenu::Open {
                                            CalendarSubmenu::None
                                        } else {
                                            CalendarSubmenu::Open
                                        };
                                        this.submenu_row_y = px(52.);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                self.menu_row(
                                    "calendar-event-context-forward",
                                    tr(self.locale, "calendar-menu.forward", "Encaminhar"),
                                    "SendRegular",
                                    "brand",
                                    true,
                                    submenu == CalendarSubmenu::Forward,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::Forward, px(92.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.submenu = if this.submenu == CalendarSubmenu::Forward {
                                            CalendarSubmenu::None
                                        } else {
                                            CalendarSubmenu::Forward
                                        };
                                        this.submenu_row_y = px(92.);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                self.menu_row(
                                    "calendar-event-context-show-as",
                                    tr(self.locale, "calendar-menu.showAs", "Mostrar como"),
                                    "ShapesRegular",
                                    "muted",
                                    true,
                                    submenu == CalendarSubmenu::ShowAs,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::ShowAs, px(132.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.submenu = if this.submenu == CalendarSubmenu::ShowAs {
                                            CalendarSubmenu::None
                                        } else {
                                            CalendarSubmenu::ShowAs
                                        };
                                        this.submenu_row_y = px(132.);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                self.menu_row(
                                    "calendar-event-context-categories",
                                    tr(self.locale, "calendar-menu.categorize", "Categorizar"),
                                    "TagRegular",
                                    "brand",
                                    true,
                                    submenu == CalendarSubmenu::Categories,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::Categories, px(172.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.submenu =
                                            if this.submenu == CalendarSubmenu::Categories {
                                                CalendarSubmenu::None
                                            } else {
                                                CalendarSubmenu::Categories
                                            };
                                        this.submenu_row_y = px(172.);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                self.menu_row(
                                    "calendar-event-context-private",
                                    tr(self.locale, "calendar-menu.private", "Privado"),
                                    "LockClosedRegular",
                                    "warning",
                                    false,
                                    self.is_private,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::None, px(0.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.emit(
                                            CalendarMenuAction::TogglePrivate(!this.is_private),
                                            cx,
                                        )
                                    },
                                )),
                            )
                            .child(div().h(px(1.)).my(px(4.)).bg(rgb(t.line)))
                            .child(
                                self.menu_row(
                                    "calendar-event-context-duplicate",
                                    tr(
                                        self.locale,
                                        "calendar-menu.duplicate",
                                        "Duplicar este evento",
                                    ),
                                    "CopyRegular",
                                    "muted",
                                    false,
                                    false,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::None, px(0.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.emit(CalendarMenuAction::Duplicate, cx),
                                )),
                            )
                            .child(
                                self.menu_row(
                                    "calendar-event-context-save-ics",
                                    tr(self.locale, "calendar-menu.saveIcs", "Salvar como .ics"),
                                    "ArrowDownloadRegular",
                                    "muted",
                                    false,
                                    false,
                                )
                                .on_mouse_move(cx.listener(|this, _, _, cx| {
                                    this.hover_submenu(CalendarSubmenu::None, px(0.), cx)
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.emit(CalendarMenuAction::SaveIcs, cx),
                                )),
                            )
                            .child(
                                self.menu_row(
                                    "calendar-event-context-delete",
                                    tr(self.locale, "calendar-menu.delete", "Excluir"),
                                    "DeleteRegular",
                                    "danger",
                                    is_series,
                                    submenu == CalendarSubmenu::Delete,
                                )
                                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                    if is_series {
                                        this.hover_submenu(CalendarSubmenu::Delete, px(352.), cx)
                                    } else {
                                        this.hover_submenu(CalendarSubmenu::None, px(0.), cx)
                                    }
                                }))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if is_series {
                                            this.submenu =
                                                if this.submenu == CalendarSubmenu::Delete {
                                                    CalendarSubmenu::None
                                                } else {
                                                    CalendarSubmenu::Delete
                                                };
                                            cx.notify();
                                        } else {
                                            this.emit(CalendarMenuAction::DeleteOccurrence, cx);
                                        }
                                        this.submenu_row_y = px(352.);
                                    },
                                )),
                            ),
                    )
                    .child(if subitems.is_empty() {
                        div().size_0().into_any_element()
                    } else {
                        div()
                            .absolute()
                            .left(submenu_left - left)
                            .top(submenu_top - top)
                            .w(px(230.))
                            .p(px(4.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(t.color_rgb("chatMenuBackground")))
                            .shadow(crate::ui::shared::floating_surface_shadow())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .children(subitems.into_iter().enumerate().filter_map(
                                |(index, (label, action))| {
                                    if action == CalendarMenuAction::Join && !self.has_join {
                                        return None;
                                    }
                                    // Qt compares the submenu model keys ("free",
                                    // "elsewhere", "tentative", "busy", "oof") with
                                    // showAs, so the checkmark never appears for
                                    // workingElsewhere/outOfOffice
                                    // (CalendarEventContextMenu.qml submenu delegate).
                                    let selected = match &action {
                                        CalendarMenuAction::ShowAs(value) => {
                                            value == &self.show_as
                                                && !matches!(
                                                    value.as_str(),
                                                    "workingElsewhere" | "outOfOffice"
                                                )
                                        }
                                        CalendarMenuAction::Categorize(value) => self
                                            .category
                                            .split(", ")
                                            .any(|category| category == value),
                                        _ => false,
                                    };
                                    Some(
                                        self.menu_row(
                                            format!("calendar-event-submenu-{index}"),
                                            label,
                                            "",
                                            "muted",
                                            false,
                                            selected,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.emit(action.clone(), cx)
                                            }),
                                        ),
                                    )
                                },
                            ))
                            .into_any_element()
                    }),
            )
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    this.emit(CalendarMenuAction::Dismiss, cx);
                }
            }));
        if self.closing {
            // Qt also scales the whole menu on entry/exit. GPUI 0.3.0 has no
            // subtree transform that keeps hit testing in sync; the SVG
            // transform API affects painted vectors only. Keep this transition
            // isolated so it can switch when GPUI adds that capability.
            menu.with_animation(
                "calendar-event-context-menu-exit",
                Animation::new(Duration::from_millis(100))
                    .with_easing(|delta| delta * delta * delta),
                |element, delta| element.opacity(1.0 - delta),
            )
            .into_any_element()
        } else {
            menu.with_animation(
                "calendar-event-context-menu-enter",
                Animation::new(Duration::from_millis(140))
                    .with_easing(|delta| 1.0 - (1.0 - delta).powi(3)),
                |element, delta| element.opacity(delta),
            )
            .into_any_element()
        }
    }
}
