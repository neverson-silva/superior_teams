use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr, tr_args},
    shared::StyledToolTip,
    theme::Theme,
};
use chrono::Datelike;
use gpui::{Context, Render, SharedString, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

/// Calls and day-agenda pane from `chat/CallsSidebar.qml`.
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

#[derive(Clone, Copy)]
struct CallRecord {
    peer: &'static str,
    timestamp: &'static str,
    direction: &'static str,
    status: &'static str,
    duration: &'static str,
    meeting: bool,
}

const CALLS: [CallRecord; 8] = [
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "02/12",
        direction: "outgoing",
        status: "Efetuada",
        duration: "2 min",
        meeting: false,
    },
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "02/12",
        direction: "outgoing",
        status: "Efetuada",
        duration: "2 s",
        meeting: false,
    },
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "02/12",
        direction: "incoming",
        status: "Recebida",
        duration: "41 s",
        meeting: false,
    },
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "02/12",
        direction: "incoming",
        status: "Recebida",
        duration: "3 min",
        meeting: false,
    },
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "01/12",
        direction: "incoming",
        status: "Recebida",
        duration: "5 min",
        meeting: true,
    },
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "30/11",
        direction: "outgoing",
        status: "Efetuada",
        duration: "2 min",
        meeting: false,
    },
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "24/11",
        direction: "outgoing",
        status: "Efetuada",
        duration: "6 min",
        meeting: true,
    },
    CallRecord {
        peer: "Gustavo Andrade Lemos",
        timestamp: "24/11",
        direction: "incoming",
        status: "Perdidas",
        duration: "",
        meeting: false,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CallCounts {
    all: usize,
    meetings: usize,
    missed: usize,
}

fn call_counts() -> CallCounts {
    CallCounts {
        all: CALLS.len(),
        meetings: CALLS.iter().filter(|call| call.meeting).count(),
        missed: CALLS
            .iter()
            .filter(|call| call.status == "Perdidas")
            .count(),
    }
}

struct AgendaRecord {
    hour: &'static str,
    duration: &'static str,
    title: &'static str,
    detail: &'static str,
    status: &'static str,
    has_join: bool,
}

const AGENDA: [AgendaRecord; 3] = [
    AgendaRecord {
        hour: "10:00",
        duration: "10:15",
        title: "Daily - Finance & DX Platform",
        detail: "Reuniões do Microsoft Teams",
        status: "Encerrada",
        has_join: false,
    },
    AgendaRecord {
        hour: "12:30",
        duration: "13:45",
        title: "Almoço",
        detail: "Link de reunião indisponível neste evento.",
        status: "",
        has_join: false,
    },
    AgendaRecord {
        hour: "14:00",
        duration: "14:15",
        title: "\"Daily\" banking",
        detail: "Reuniões do Microsoft Teams",
        status: "",
        has_join: true,
    },
];

pub(super) fn render(
    theme: Theme,
    locale: Locale,
    active_tab: String,
    active_filter: String,
    panel_width: f32,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_calendar: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_tab: impl Fn(String, &mut gpui::App) + 'static,
    on_filter: impl Fn(String, &mut gpui::App) + 'static,
    on_join: impl Fn(String, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let _profile = crate::dev_profiling::profile_scope("ui.chat.calls_sidebar.render_fn_1");
    let active_tab_id = active_tab.as_str();
    let active_filter_id = active_filter.as_str();
    let on_tab = Rc::new(on_tab);
    let on_filter = Rc::new(on_filter);
    let on_calendar = Rc::new(on_calendar);
    let on_join = Rc::new(on_join);
    let header = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(56.))
        .px(px(14.))
        .border_b_1()
        .border_color(rgb(theme.line))
        .child(icon_tile(theme, "CallRegular", 20.))
        .child(
            div()
                .flex_1()
                .text_size(px(16.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(tr(locale, "calls.calls", "Chamadas")),
        )
        .child(icon_button(
            theme,
            locale,
            "ArrowClockwiseRegular",
            "calls-refresh",
            "calls.refreshCalls",
            "Atualizar chamadas",
            || {},
        ))
        .child(
            div()
                .id("calls-close")
                .size(px(32.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(18.))
                .text_color(rgb(theme.muted))
                .hover(|s| s.bg(theme.color("surface3")))
                .cursor_pointer()
                .child(fluent_icon(
                    "DismissRegular",
                    if theme.is_dark { "muted" } else { "light" },
                    17.,
                ))
                .tooltip(move |_, cx| {
                    cx.new(|_| {
                        StyledToolTip::new(theme, tr(locale, "calls.closePane", "Fechar painel"))
                    })
                    .into()
                })
                .on_click(on_close),
        );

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
                .relative()
                .flex_1()
                .h(px(46.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(if selected {
                    theme.brand_bright
                } else {
                    theme.muted
                }))
                .hover(|s| s.bg(theme.color("surface3")))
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
                            .bg(rgb(theme.brand)),
                    )
                })
                .on_click(move |_, _, cx| on_tab(key_owned.clone(), cx))
        });
    let tabs = div()
        .flex()
        .h(px(46.))
        .border_b_1()
        .border_color(rgb(theme.line))
        .children(tab_items);

    let body = if active_tab_id == "agenda" {
        agenda_content(theme, locale, on_calendar.clone(), on_join.clone()).into_any_element()
    } else {
        calls_content(
            theme,
            locale,
            active_filter_id,
            on_filter.clone(),
            on_calendar.clone(),
        )
        .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .w(px(panel_width))
        .h_full()
        .border_l_1()
        .border_color(rgb(theme.line))
        .bg(theme.color("surface1"))
        .child(header)
        .child(tabs)
        .child(body)
}

fn icon_tile(_theme: Theme, icon_name: &'static str, size: f32) -> gpui::Div {
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(fluent_icon(icon_name, "brand", (size * 0.8).max(16.)))
}

fn icon_button(
    theme: Theme,
    locale: Locale,
    icon_name: &'static str,
    id: &'static str,
    tooltip_key: &'static str,
    tooltip_fallback: &'static str,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(32.))
        .flex_none()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(theme.muted))
        .hover(|s| s.bg(rgb(theme.surface2)))
        .active(|s| s.bg(theme.color("surface3")))
        .cursor_pointer()
        .child(fluent_icon(
            icon_name,
            if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
                "brand"
            } else if theme.is_dark {
                "muted"
            } else {
                "light"
            },
            16.,
        ))
        .tooltip(move |_, cx| {
            cx.new(|_| StyledToolTip::new(theme, tr(locale, tooltip_key, tooltip_fallback)))
                .into()
        })
        .on_click(move |_, _, _| on_click())
}

fn icon_slot(icon_name: &'static str, tone: &'static str, size: f32) -> impl IntoElement {
    div()
        .size(px(size + 2.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(fluent_icon(icon_name, tone, size))
}

fn secondary_button(
    theme: Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    leading_icon: &'static str,
    trailing_icon: Option<&'static str>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .h(px(36.))
        .flex_none()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(theme.color("surface1"))
        .hover(|s| s.bg(rgb(theme.surface2)))
        .active(|s| s.bg(theme.color("surface3")))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(theme.brand_bright))
        .cursor_pointer()
        .child(icon_slot(leading_icon, "brand", 16.))
        .child(
            div()
                .h_full()
                .flex()
                .items_center()
                .line_height(px(18.))
                .child(label.into()),
        )
        .when_some(trailing_icon, |element, icon| {
            element.child(icon_slot(icon, "muted", 14.))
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
    div()
        .id(id)
        .w_full()
        .h(px(32.))
        .flex_none()
        .rounded(px(6.))
        .bg(rgb(theme.brand))
        .hover(|s| s.bg(theme.color("brandHover")))
        .active(|s| s.bg(theme.color("brandPressed")))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.color("textOnAccent"))
        .cursor_pointer()
        .child(icon_slot(icon_name, "light", 15.))
        .child(
            div()
                .h_full()
                .flex()
                .items_center()
                .line_height(px(18.))
                .child(label.into()),
        )
        .on_click(on_click)
}

fn calls_content<F, C>(
    theme: Theme,
    locale: Locale,
    active_filter: &str,
    on_filter: Rc<F>,
    on_calendar: Rc<C>,
) -> impl IntoElement
where
    F: Fn(String, &mut gpui::App) + 'static,
    C: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
    let counts = call_counts();
    let recent_count = counts.all.to_string();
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
        let text_color = if selected {
            theme.color("textOnAccent")
        } else {
            rgb(theme.muted)
        };
        let on_filter = on_filter.clone();
        div()
            .id(SharedString::from(format!("calls-filter-{key}")))
            .h(px(28.))
            .flex_none()
            .px(px(10.))
            .rounded(px(8.))
            .bg(if selected {
                rgb(theme.brand)
            } else {
                theme.color("transparent")
            })
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .text_color(text_color)
            .cursor_pointer()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(if selected { theme.brand } else { theme.line })),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .child(format!("{label} {count}")),
            )
            .on_click(move |_, _, cx| on_filter(key_owned.clone(), cx))
    });

    let mut children: Vec<gpui::AnyElement> = Vec::new();
    let on_calendar_for_primary = on_calendar.clone();
    let meetings_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(9.))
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
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(locale, "calls.meetings", "Reuniões")),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .text_size(px(10.))
                                .line_height(px(14.))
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

    children.push(
        div()
            .w_full()
            .h(px(50.))
            .flex_none()
            .px(px(2.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon_tile(theme, "ClockRegular", 20.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr(locale, "calls.callTime", "Tempo em chamadas")),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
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
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.brand_bright))
                    .child("—"),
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
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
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
                    .overflow_hidden()
                    .children(filter_items),
            )
            .into_any_element(),
    );

    let call_rows = CALLS
        .iter()
        .enumerate()
        .filter_map(|(index, call)| {
            let missed = call.status == "Perdidas";
            if (active_filter == "meetings" && !call.meeting)
                || (active_filter == "missed" && !missed)
            {
                return None;
            }
            let row_group = SharedString::from(format!("call-history-row-{index}"));
            Some(
                div()
                    .id(row_group.clone())
                    .group(row_group.clone())
                    .relative()
                    .w_full()
                    .h(px(super::chat_list_item::CHAT_LIST_ROW_HEIGHT))
                    .flex_none()
                    .pl(px(5.))
                    .pr(px(8.))
                    .rounded(px(8.))
                    .bg(theme.color("chatItemBackground"))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().absolute().inset_0().rounded(px(8.)).group_hover(
                        row_group,
                        |style| {
                            style
                                .border_1()
                                .border_color(theme.color("chatItemHoverBorder"))
                        },
                    ))
                    .child(icon_slot(
                        if missed {
                            "CallMissedRegular"
                        } else if call.direction == "incoming" {
                            "CallInboundRegular"
                        } else {
                            "CallOutboundRegular"
                        },
                        if missed { "danger" } else { "brand" },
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
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(call.peer),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(10.))
                                            .text_color(rgb(theme.muted))
                                            .child(call.timestamp),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(if call.duration.is_empty() {
                                        call.status.to_owned()
                                    } else {
                                        format!("{} · {}", call.status, call.duration)
                                    }),
                            ),
                    )
                    .into_any_element(),
            )
        })
        .collect::<Vec<_>>();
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
    children.push(
        secondary_button(
            theme,
            "calls-schedule-next",
            tr(locale, "calls.scheduleNext", "Programar próxima chamada"),
            "CalendarAddRegular",
            None,
            move |event, window, cx| on_calendar_schedule(event, window, cx),
        )
        .into_any_element(),
    );

    div()
        .id("calls-tab-content")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .gap(px(10.))
        .px(px(14.))
        .py(px(12.))
        .overflow_y_scroll()
        .children(children)
}

fn agenda_content<C, J>(
    theme: Theme,
    locale: Locale,
    on_calendar: Rc<C>,
    on_join: Rc<J>,
) -> impl IntoElement
where
    C: Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    J: Fn(String, &gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
    let now = chrono::Local::now();
    let weekdays = [
        "domingo",
        "segunda-feira",
        "terça-feira",
        "quarta-feira",
        "quinta-feira",
        "sexta-feira",
        "sábado",
    ];
    let months = [
        "janeiro",
        "fevereiro",
        "março",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
    ];
    let today_label = format!(
        "{}, {} de {}",
        weekdays[now.weekday().num_days_from_sunday() as usize],
        now.day(),
        months[now.month0() as usize]
    );
    let today = div()
        .w_full()
        .h(px(64.))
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
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(locale, "calls.today", "Agenda de hoje")),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .text_size(px(11.))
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
            || {},
        ));

    let event_cards = AGENDA.iter().map(|event| {
        let title = event.title.to_owned();
        div()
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
                            .child(icon_slot("CalendarMonthRegular", "muted", 15.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(event.title),
                            ),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(format!(
                                "{} – {}{}",
                                event.hour,
                                event.duration,
                                if event.status.is_empty() {
                                    String::new()
                                } else {
                                    format!(" · {}", event.status)
                                }
                            )),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(rgb(theme.muted))
                            .child(event.detail),
                    )
                    .when(event.has_join, |column| {
                        column.child(primary_button(
                            theme,
                            "calls-join-meeting",
                            tr(locale, "calls.joinMeeting", "Entrar na reunião"),
                            "VideoRegular",
                            {
                                let title = title.clone();
                                let on_join = on_join.clone();
                                move |event, window, cx| on_join(title.clone(), event, window, cx)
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
            |_, _, _, _| {},
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{CALLS, call_counts};

    #[test]
    fn summary_counts_are_derived_from_call_records() {
        let counts = call_counts();

        assert_eq!(counts.all, CALLS.len());
        assert_eq!(
            counts.meetings,
            CALLS.iter().filter(|call| call.meeting).count()
        );
        assert_eq!(
            counts.missed,
            CALLS
                .iter()
                .filter(|call| call.status == "Perdidas")
                .count()
        );
    }
}
