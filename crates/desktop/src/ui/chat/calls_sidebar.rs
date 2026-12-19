use crate::domain::{
    calendar::CalendarEvent,
    call_history::{CallDirection, CallHistoryEntry, CallOutcome},
};
use crate::ui::{
    i18n::{Locale, tr, tr_args},
    shared::{StyledToolTip, SurfaceEdge, SurfaceElevation, elevated_divider},
    teams::TeamTextField,
    theme::Theme,
};
use chrono::Local;
use gpui::{Context, Render, SharedString, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

/// Calls and day-agenda pane composed from the signed-in account's data.
pub struct CallsSidebar {
    pub theme: Theme,
    pub locale: Locale,
    pub active_tab: String,
    pub active_filter: String,
}

impl CallsSidebar {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            active_tab: "calls".into(),
            active_filter: "all".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CallCounts {
    all: usize,
    meetings: usize,
    missed: usize,
}

fn call_counts(calls: &[CallHistoryEntry]) -> CallCounts {
    CallCounts {
        all: calls.len(),
        meetings: calls.iter().filter(|call| call.is_meeting).count(),
        missed: calls
            .iter()
            .filter(|call| {
                call.direction == CallDirection::Incoming && call.outcome == CallOutcome::Missed
            })
            .count(),
    }
}

fn format_call_timestamp(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|value| value.with_timezone(&Local))
        .map(|value| {
            if value.date_naive() == Local::now().date_naive() {
                value.format("%H:%M").to_string()
            } else {
                value.format("%d/%m").to_string()
            }
        })
        .unwrap_or_default()
}

fn format_call_duration(seconds: Option<i64>, locale: Locale) -> String {
    let Some(seconds) = seconds else {
        return String::new();
    };
    if seconds >= 3600 {
        format!("{} {}", seconds / 3600, tr(locale, "calls.hour", "h"))
    } else if seconds >= 60 {
        format!("{} {}", seconds / 60, tr(locale, "calls.minute", "min"))
    } else {
        format!("{} {}", seconds, tr(locale, "calls.second", "s"))
    }
}

pub(super) fn render(
    theme: Theme,
    locale: Locale,
    active_tab: String,
    active_filter: String,
    join_invitation_input: Option<gpui::Entity<TeamTextField>>,
    join_passcode_input: Option<gpui::Entity<TeamTextField>>,
    call_history_json: String,
    call_history_busy: bool,
    call_history_issue: String,
    agenda_json: String,
    panel_width: f32,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_calendar: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_tab: impl Fn(String, &mut gpui::App) + 'static,
    on_filter: impl Fn(String, &mut gpui::App) + 'static,
    on_refresh: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_call: impl Fn(CallHistoryEntry, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_join: impl Fn(CalendarEvent, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_join_by_input: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let _profile = crate::dev_profiling::profile_scope("ui.chat.calls_sidebar.render_fn_1");
    let active_tab_id = active_tab.as_str();
    let active_filter_id = active_filter.as_str();
    let on_tab = Rc::new(on_tab);
    let on_filter = Rc::new(on_filter);
    let on_calendar = Rc::new(on_calendar);
    let on_refresh = Rc::new(on_refresh);
    let on_call = Rc::new(on_call);
    let on_join = Rc::new(on_join);
    let on_join_by_input = Rc::new(on_join_by_input);
    let on_refresh_header = on_refresh.clone();
    let header = div()
        .relative()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(super::chat_layout::HEADER_HEIGHT))
        .pl(px(12.))
        .pr(px(10.))
        .bg(rgb(theme.color_rgb("chatListHeaderBackground")))
        .child(
            div()
                .flex_1()
                .text_size(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(tr(locale, "calls.calls", "Chamadas")),
        )
        .child(elevated_divider(
            theme,
            SurfaceEdge::Bottom,
            SurfaceElevation::Subtle,
            theme.line,
            px(1.),
            px(0.),
        ))
        .child(icon_button(
            theme,
            locale,
            "ArrowClockwiseRegular",
            "calls-refresh",
            "calls.refreshCalls",
            "Atualizar chamadas",
            move |event, window, cx| on_refresh_header(event, window, cx),
        ))
        .child(icon_button(
            theme,
            locale,
            "DismissRegular",
            "calls-close",
            "calls.closePane",
            "Fechar painel",
            on_close,
        ));

    let tab_items = [("calls", "Chamadas"), ("agenda", "Agenda do dia")]
        .into_iter()
        .map(|(key, fallback)| {
            let key_owned = key.to_owned();
            let selected = active_tab_id == key;
            let label: SharedString = if key == "calls" {
                tr(locale, "calls.calls", fallback)
            } else {
                tr(locale, "calls.todayAgenda", fallback)
            };
            let on_tab = on_tab.clone();
            div()
                .id(SharedString::from(format!("calls-tab-{key}")))
                .role(gpui::Role::Tab)
                .aria_label(label.clone())
                .aria_selected(selected)
                .focusable()
                .tab_stop(selected)
                .relative()
                .flex_1()
                .h(px(48.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(if selected { theme.text } else { theme.muted }))
                .hover(|s| s.bg(theme.color("surface3")))
                .focus_visible(|style| {
                    style
                        .border_b_2()
                        .border_color(rgb(theme.color_rgb("focusOutline")))
                })
                .cursor_pointer()
                .child(label)
                .when(selected, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(16.))
                            .right(px(16.))
                            .bottom(px(0.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(rgb(theme.brand)),
                    )
                })
                .on_click(move |_, _, cx| on_tab(key_owned.clone(), cx))
        });
    let tabs = div()
        .relative()
        .flex()
        .h(px(48.))
        .flex_none()
        .border_b_1()
        .border_color(rgb(theme.line))
        .children(tab_items);

    let body = if active_tab_id == "agenda" {
        agenda_content(
            theme,
            locale,
            &agenda_json,
            on_calendar.clone(),
            on_join.clone(),
            on_refresh.clone(),
        )
        .into_any_element()
    } else {
        calls_content(
            theme,
            locale,
            active_filter_id,
            &call_history_json,
            call_history_busy,
            &call_history_issue,
            on_filter.clone(),
            on_calendar.clone(),
            on_refresh.clone(),
            on_call.clone(),
            join_invitation_input,
            join_passcode_input,
            on_join_by_input.clone(),
        )
        .into_any_element()
    };

    div()
        .relative()
        .flex()
        .flex_col()
        .w(px(panel_width))
        .h_full()
        .bg(theme.chat_list_surface_background())
        .child(header)
        .child(tabs)
        .child(body)
        .child(elevated_divider(
            theme,
            SurfaceEdge::Left,
            SurfaceElevation::Subtle,
            theme.chat_panel_boundary(),
            px(1.),
            px(0.),
        ))
}

fn icon_tile(theme: Theme, icon_name: &'static str, size: f32) -> gpui::Div {
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::assets::tinted_fluent_icon(
            icon_name,
            theme.muted,
            (size * 0.8).max(16.),
        ))
}

fn icon_button(
    theme: Theme,
    locale: Locale,
    icon_name: &'static str,
    id: &'static str,
    tooltip_key: &'static str,
    tooltip_fallback: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label = tr(locale, tooltip_key, tooltip_fallback);
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .size(px(32.))
        .flex_none()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(theme.muted))
        .hover(|s| s.bg(rgb(theme.surface2)))
        .active(|s| s.bg(theme.color("surface3")))
        .focus_visible(|style| {
            style
                .border_2()
                .border_color(rgb(theme.color_rgb("focusOutline")))
        })
        .cursor_pointer()
        .child(crate::ui::assets::tinted_fluent_icon(
            icon_name,
            theme.muted,
            16.,
        ))
        .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(theme, label.clone())).into())
        .on_click(on_click)
}

fn icon_slot(icon_name: &'static str, color: u32, size: f32) -> impl IntoElement {
    div()
        .size(px(size + 2.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::assets::tinted_fluent_icon(
            icon_name, color, size,
        ))
}

fn secondary_button(
    theme: Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    leading_icon: &'static str,
    trailing_icon: Option<&'static str>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .w_full()
        .h(px(36.))
        .flex_none()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(theme.color("transparent"))
        .hover(|s| s.bg(rgb(theme.surface2)))
        .active(|s| s.bg(theme.color("surface3")))
        .focus_visible(|style| {
            style
                .border_2()
                .border_color(rgb(theme.color_rgb("focusOutline")))
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(theme.text))
        .cursor_pointer()
        .child(icon_slot(leading_icon, theme.muted, 16.))
        .child(
            div()
                .h_full()
                .flex()
                .items_center()
                .line_height(px(18.))
                .child(label),
        )
        .when_some(trailing_icon, |element, icon| {
            element.child(icon_slot(icon, theme.muted, 14.))
        })
        .on_click(on_click)
}

fn primary_button(
    theme: Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    icon_name: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .w_full()
        .h(px(32.))
        .flex_none()
        .rounded(px(6.))
        .bg(rgb(theme.brand))
        .hover(|s| s.bg(theme.color("brandHover")))
        .active(|s| s.bg(theme.color("brandPressed")))
        .focus_visible(|style| {
            style
                .border_2()
                .border_color(rgb(theme.color_rgb("focusOutline")))
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.color("textOnAccent"))
        .cursor_pointer()
        .child(icon_slot(icon_name, theme.color_rgb("textOnAccent"), 15.))
        .child(
            div()
                .h_full()
                .flex()
                .items_center()
                .line_height(px(18.))
                .child(label),
        )
        .on_click(on_click)
}

fn calls_content<F, C, R, A, J>(
    theme: Theme,
    locale: Locale,
    active_filter: &str,
    entries_json: &str,
    busy: bool,
    issue: &str,
    on_filter: Rc<F>,
    on_calendar: Rc<C>,
    on_refresh: Rc<R>,
    on_call: Rc<A>,
    join_invitation_input: Option<gpui::Entity<TeamTextField>>,
    join_passcode_input: Option<gpui::Entity<TeamTextField>>,
    on_join_by_input: Rc<J>,
) -> impl IntoElement
where
    F: Fn(String, &mut gpui::App) + 'static,
    C: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    R: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    A: Fn(CallHistoryEntry, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    J: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
    let entries = serde_json::from_str::<Vec<CallHistoryEntry>>(entries_json).unwrap_or_default();
    let counts = call_counts(&entries);
    let total_seconds = entries
        .iter()
        .filter_map(|entry| entry.duration_seconds)
        .sum::<i64>();
    let call_time = format_call_duration(Some(total_seconds), locale);
    let recent_count = counts.all.to_string();
    let selected_chip_color = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        theme.brand
    } else if theme.is_dark {
        0x5053B2
    } else {
        theme.brand
    };
    let filter_items = [
        ("all", tr(locale, "calls.all", "Todas"), counts.all),
        (
            "meetings",
            tr(locale, "calls.meetings", "Reuniões"),
            counts.meetings,
        ),
        (
            "missed",
            tr(locale, "calls.missed", "Perdidas"),
            counts.missed,
        ),
    ]
    .into_iter()
    .map(|(key, label, count)| {
        let key_owned = key.to_owned();
        let selected = key == active_filter;
        let chip_label = SharedString::from(format!("{label} {count}"));
        let text_color = if selected {
            theme.color("textOnAccent")
        } else {
            rgb(theme.muted)
        };
        let on_filter = on_filter.clone();
        div()
            .id(SharedString::from(format!("calls-filter-{key}")))
            .role(gpui::Role::Button)
            .aria_label(chip_label.clone())
            .focusable()
            .tab_stop(true)
            .h(px(24.))
            .flex_none()
            .px(px(12.))
            .rounded_full()
            .bg(if selected {
                rgb(selected_chip_color)
            } else {
                theme.color("transparent")
            })
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(text_color)
            .focus_visible(|style| {
                style
                    .border_2()
                    .border_color(rgb(theme.color_rgb("focusOutline")))
            })
            .cursor_pointer()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if selected {
                        selected_chip_color
                    } else {
                        theme.line
                    })),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .child(chip_label),
            )
            .hover(|style| style.opacity(0.92))
            .on_click(move |_, _, cx| on_filter(key_owned.clone(), cx))
    });

    let mut children: Vec<gpui::AnyElement> = Vec::new();
    let on_calendar_for_primary = on_calendar.clone();
    let meetings_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon_tile(theme, "VideoRegular", 22.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(tr(locale, "calls.meetings", "Reuniões")),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(theme.muted))
                                .whitespace_normal()
                                .child(tr(
                                    locale,
                                    "meeting.calendarOnly",
                                    "Para iniciar uma reunião, abra o calendário e escolha Reunir agora.",
                                )),
                        ),
                ),
        )
        .child(secondary_button(
            theme,
            "calls-open-calendar-card",
            tr(locale, "meeting.openCalendar", "Abrir calendário"),
            "CalendarMonthRegular",
            Some("ChevronRightRegular"),
            move |event, window, cx| on_calendar_for_primary(event, window, cx),
        ));
    children.push(meetings_section.into_any_element());

    if let (Some(join_invitation_input), Some(join_passcode_input)) =
        (join_invitation_input, join_passcode_input)
    {
        children.push(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(tr(locale, "calls.joinWithId", "Entrar com link ou ID")),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "calls.joinWithIdHelp",
                            "Cole um link do Teams ou informe o ID e o código de acesso.",
                        )),
                )
                .child(join_invitation_input)
                .child(join_passcode_input)
                .child(secondary_button(
                    theme,
                    "calls-join-with-id",
                    tr(locale, "calls.joinWithIdButton", "Continuar"),
                    "VideoRegular",
                    None,
                    move |event, window, cx| on_join_by_input(event, window, cx),
                ))
                .into_any_element(),
        );
    }

    children.push(
        div()
            .w_full()
            .h(px(54.))
            .flex_none()
            .px(px(2.))
            .flex()
            .items_center()
            .gap(px(9.))
            .child(icon_tile(theme, "ClockRegular", 19.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(tr(locale, "calls.callTime", "Tempo em chamadas")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(tr_args(
                                locale,
                                "calls.recentRecords",
                                "{n} registros recentes",
                                [("n", recent_count.as_str())],
                            )),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme.text))
                    .child(call_time),
            )
            .into_any_element(),
    );

    children.push(
        div()
            .w_full()
            .h(px(1.))
            .flex_none()
            .bg(rgb(theme.line))
            .into_any_element(),
    );

    children.push(
        div()
            .w_full()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(tr(locale, "calls.recentCalls", "Chamadas recentes")),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .flex_none()
                    .items_center()
                    .gap(px(5.))
                    .children(filter_items),
            )
            .into_any_element(),
    );

    if busy {
        children.push(
            div()
                .w_full()
                .py(px(8.))
                .text_size(px(12.))
                .text_color(rgb(theme.muted))
                .child(tr(
                    locale,
                    "calls.loadingCalls",
                    "Carregando chamadas do Teams…",
                ))
                .into_any_element(),
        );
    }
    if !issue.trim().is_empty() {
        let on_refresh = on_refresh.clone();
        children.push(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(theme.color("danger"))
                .child(issue.to_owned())
                .child(secondary_button(
                    theme,
                    "calls-history-retry",
                    tr(locale, "calls.retry", "Tentar novamente"),
                    "ArrowClockwiseRegular",
                    None,
                    move |event, window, cx| on_refresh(event, window, cx),
                ))
                .into_any_element(),
        );
    }

    let call_rows = entries
        .iter()
        .enumerate()
        .filter_map(|(index, call)| {
            let missed =
                call.direction == CallDirection::Incoming && call.outcome == CallOutcome::Missed;
            if (active_filter == "meetings" && !call.is_meeting)
                || (active_filter == "missed" && !missed)
            {
                return None;
            }
            let status = if missed {
                tr(locale, "calls.unanswered", "Sem resposta")
            } else if call.outcome == CallOutcome::Declined {
                tr(locale, "calls.declined", "Recusada")
            } else if call.is_meeting {
                tr(locale, "calls.meeting", "Reunião")
            } else if call.direction == CallDirection::Incoming {
                tr(locale, "calls.received", "Recebida")
            } else {
                tr(locale, "calls.placed", "Efetuada")
            };
            let duration = format_call_duration(call.duration_seconds, locale);
            let peer = call.peer_name.clone().unwrap_or_else(|| {
                tr(locale, "calls.contactUnknown", "Contato sem identificação").to_string()
            });
            let timestamp = format_call_timestamp(&call.started_at);
            let row_group = SharedString::from(format!("call-history-row-{index}"));
            let callback_entry = call.clone();
            let on_call = on_call.clone();
            let has_action = call.peer_id.is_some() || call.thread_id.is_some();
            Some(
                div()
                    .id(row_group.clone())
                    .group(row_group.clone())
                    .relative()
                    .w_full()
                    .h(px(super::chat_list_item::CHAT_LIST_ROW_HEIGHT))
                    .flex_none()
                    .pl(px(6.))
                    .pr(px(8.))
                    .rounded(px(6.))
                    .bg(theme.color("chatItemBackground"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(has_action, |row| {
                        row.role(gpui::Role::Button)
                            .aria_label(SharedString::from(peer.clone()))
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .focus_visible(|style| {
                                style
                                    .border_2()
                                    .border_color(rgb(theme.color_rgb("focusOutline")))
                            })
                    })
                    .child(div().absolute().inset_0().rounded(px(6.)).group_hover(
                        row_group,
                        |style| {
                            style
                                .border_1()
                                .border_color(theme.color("chatItemHoverBorder"))
                                .bg(theme.color("surface2"))
                        },
                    ))
                    .child(icon_slot(
                        if call.is_meeting {
                            "VideoRegular"
                        } else if missed {
                            "CallMissedRegular"
                        } else if call.direction == CallDirection::Incoming {
                            "CallInboundRegular"
                        } else {
                            "CallOutboundRegular"
                        },
                        if missed {
                            theme.color_rgb("danger")
                        } else {
                            theme.muted
                        },
                        19.,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(gpui::FontWeight::NORMAL)
                                            .child(peer),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(rgb(theme.muted))
                                            .child(timestamp),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(if missed {
                                        theme.color("danger")
                                    } else {
                                        rgb(theme.muted)
                                    })
                                    .child(if duration.is_empty() {
                                        status.to_string()
                                    } else {
                                        format!("{status} · {duration}")
                                    }),
                            ),
                    )
                    .cursor_pointer()
                    .on_click(move |event, window, cx| {
                        on_call(callback_entry.clone(), event, window, cx)
                    })
                    .into_any_element(),
            )
        })
        .collect::<Vec<_>>();
    if call_rows.is_empty() && !busy && issue.trim().is_empty() {
        children.push(
            div()
                .w_full()
                .py(px(12.))
                .text_size(px(12.))
                .text_color(rgb(theme.muted))
                .child(if entries.is_empty() {
                    tr(locale, "calls.noCalls", "O Teams não retornou chamadas.")
                } else {
                    tr(
                        locale,
                        "calls.noCallsCategory",
                        "Nenhuma chamada nesta categoria.",
                    )
                })
                .into_any_element(),
        );
    }
    children.push(
        div()
            .w_full()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(super::chat_list_item::CHAT_LIST_ROW_GAP))
            .children(call_rows)
            .into_any_element(),
    );

    let on_calendar_schedule = on_calendar.clone();
    div()
        .id("calls-tab-content")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .child(
            div()
                .id("calls-history-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .gap(px(10.))
                .px(px(14.))
                .py(px(12.))
                .overflow_y_scroll()
                .children(children),
        )
        .child(
            div()
                .flex_none()
                .px(px(14.))
                .py(px(10.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .child(secondary_button(
                    theme,
                    "calls-schedule-next",
                    tr(locale, "calls.scheduleNext", "Programar próxima chamada"),
                    "CalendarAddRegular",
                    None,
                    move |event, window, cx| on_calendar_schedule(event, window, cx),
                )),
        )
}

fn agenda_content<C, J, R>(
    theme: Theme,
    locale: Locale,
    agenda_json: &str,
    on_calendar: Rc<C>,
    on_join: Rc<J>,
    on_refresh: Rc<R>,
) -> impl IntoElement
where
    C: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    J: Fn(CalendarEvent, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    R: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
    let now = Local::now();
    let today_label = now.format("%Y-%m-%d").to_string();
    let events = serde_json::from_str::<Vec<CalendarEvent>>(agenda_json)
        .unwrap_or_default()
        .into_iter()
        .filter(|event| {
            !event.cancelled
                && chrono::DateTime::parse_from_rfc3339(&event.starts_at)
                    .ok()
                    .is_some_and(|start| {
                        start.with_timezone(&Local).date_naive() == now.date_naive()
                    })
        })
        .collect::<Vec<_>>();
    let today = div()
        .w_full()
        .h(px(60.))
        .flex_none()
        .px(px(14.))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(icon_tile(theme, "CalendarMonthRegular", 20.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(tr(locale, "calls.today", "Agenda de hoje")),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .truncate()
                        .child(today_label),
                ),
        )
        .child(icon_button(
            theme,
            locale,
            "ArrowClockwiseRegular",
            "agenda-refresh",
            "calls.refreshCalls",
            "Atualizar agenda",
            move |event, window, cx| on_refresh(event, window, cx),
        ));

    let event_cards = events.iter().enumerate().map(|(index, event)| {
        let event_to_join = event.clone();
        let starts_at = chrono::DateTime::parse_from_rfc3339(&event.starts_at)
            .ok()
            .map(|value| value.with_timezone(&Local));
        let ends_at = chrono::DateTime::parse_from_rfc3339(&event.ends_at)
            .ok()
            .map(|value| value.with_timezone(&Local));
        let time = match (starts_at, ends_at) {
            (Some(_), Some(_)) if event.all_day => {
                tr(locale, "calls.allDay", "Dia todo").to_string()
            }
            (Some(start), Some(end)) => {
                format!("{} – {}", start.format("%H:%M"), end.format("%H:%M"))
            }
            (Some(start), None) => start.format("%H:%M").to_string(),
            _ => tr(locale, "calls.allDay", "Dia todo").to_string(),
        };
        let details = event
            .organizer_name
            .clone()
            .or_else(|| event.location.clone())
            .unwrap_or_else(|| tr(locale, "calls.teamsMeeting", "Reunião do Teams").to_string());
        let join_url = event
            .join_url
            .as_deref()
            .filter(|value| !value.trim().is_empty());
        let on_join = on_join.clone();
        div()
            .id(SharedString::from(format!("agenda-event-{index}")))
            .w_full()
            .flex_none()
            .px(px(8.))
            .py(px(8.))
            .rounded(px(6.))
            .hover(|style| style.bg(rgb(theme.surface2)))
            .flex()
            .items_stretch()
            .gap(px(9.))
            .child(
                div()
                    .w(px(3.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(theme.muted2)),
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
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon_slot("CalendarMonthRegular", theme.muted, 15.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(if event.title.trim().is_empty() {
                                        tr(locale, "calls.meetingUntitled", "Reunião sem título")
                                    } else {
                                        event.title.clone().into()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(time),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(theme.muted))
                            .child(details),
                    )
                    .when(join_url.is_some(), |column| {
                        column.child(primary_button(
                            theme,
                            "calls-join-meeting",
                            tr(locale, "calls.joinMeeting", "Entrar na reunião"),
                            "VideoRegular",
                            {
                                let on_join = on_join.clone();
                                move |event, window, cx| {
                                    on_join(event_to_join.clone(), event, window, cx)
                                }
                            },
                        ))
                    }),
            )
    });

    let on_calendar_footer = on_calendar.clone();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .child(today)
        .child(div().w_full().h(px(1.)).flex_none().bg(rgb(theme.line)))
        .child(
            div()
                .id("agenda-events")
                .w_full()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .gap(px(2.))
                .px(px(10.))
                .py(px(8.))
                .overflow_y_scroll()
                .when(events.is_empty(), |body| {
                    body.child(
                        div()
                            .w_full()
                            .py(px(14.))
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(tr(locale, "calls.noMeetingToday", "Nenhuma reunião hoje")),
                    )
                })
                .children(event_cards),
        )
        .child(div().w_full().h(px(1.)).flex_none().bg(rgb(theme.line)))
        .child(div().px(px(14.)).py(px(10.)).child(secondary_button(
            theme,
            "agenda-open-full-calendar",
            tr(locale, "calls.fullCalendar", "Abrir calendário completo"),
            "CalendarMonthRegular",
            Some("ChevronRightRegular"),
            move |event, window, cx| on_calendar_footer(event, window, cx),
        )))
}

impl Render for CallsSidebar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.calls_sidebar.CallsSidebar");
        let theme = self.theme;
        let locale = self.locale;
        let active_tab = self.active_tab.clone();
        let active_filter = self.active_filter.clone();
        let weak_entity = cx.entity().downgrade();
        let tab_entity = weak_entity.clone();
        let filter_entity = weak_entity;
        render(
            theme,
            locale,
            active_tab,
            active_filter,
            None,
            None,
            "[]".into(),
            false,
            String::new(),
            "[]".into(),
            330.,
            |_, _, _| {},
            |_, _, _| {},
            move |tab, cx| {
                if let Some(entity) = tab_entity.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.active_tab = tab;
                        cx.notify();
                    });
                }
            },
            move |filter, cx| {
                if let Some(entity) = filter_entity.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.active_filter = filter;
                        cx.notify();
                    });
                }
            },
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _, _, _| {},
            |_, _, _| {},
        )
    }
}
