use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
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
    let active_tab_id = active_tab.as_str();
    let active_filter_id = active_filter.as_str();
    let on_tab = Rc::new(on_tab);
    let on_filter = Rc::new(on_filter);
    let on_calendar = Rc::new(on_calendar);
    let on_join = Rc::new(on_join);
    let header = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(56.))
        .px(px(12.))
        .border_b_1()
        .border_color(rgb(theme.line))
        .child(icon_tile(theme, "CallRegular", 32.))
        .child(
            div()
                .flex_1()
                .text_size(px(14.))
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
                .hover(|s| s.bg(rgb(theme.surface2)))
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

    let tab_items = [
        ("calls", "CallRegular", "Chamadas"),
        ("agenda", "CalendarMonthRegular", "Agenda do dia"),
    ]
    .into_iter()
    .map(|(key, glyph, fallback)| {
        let key_owned = key.to_owned();
        let selected = active_tab_id == key;
        let label: SharedString = if key == "calls" {
            format!("{}  (195)", tr(locale, "calls.calls", fallback)).into()
        } else {
            tr(locale, "calls.todayAgenda", fallback)
        };
        let on_tab = on_tab.clone();
        div()
            .id(SharedString::from(format!("calls-tab-{key}")))
            .relative()
            .flex_1()
            .h(px(48.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(if selected {
                theme.brand_bright
            } else {
                theme.muted
            }))
            .hover(|s| s.bg(rgb(theme.surface2)))
            .cursor_pointer()
            .child(fluent_icon(
                glyph,
                if selected {
                    "brand"
                } else if theme.is_dark {
                    "muted"
                } else {
                    "light"
                },
                15.,
            ))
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
        .h(px(48.))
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
        .bg(rgb(theme.surface))
        .child(header)
        .child(tabs)
        .child(body)
}

fn icon_tile(theme: Theme, icon_name: &'static str, size: f32) -> impl IntoElement {
    div()
        .size(px(size))
        .rounded(px(9.))
        .bg(rgb(theme.color_rgb("brandWash")))
        .flex()
        .items_center()
        .justify_center()
        .child(fluent_icon(icon_name, "brand", (size * 0.5).max(14.)))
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
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(theme.muted))
        .hover(|s| s.bg(rgb(theme.surface2)))
        .cursor_pointer()
        .child(fluent_icon(
            icon_name,
            if theme.is_dark { "muted" } else { "light" },
            15.,
        ))
        .tooltip(move |_, cx| {
            cx.new(|_| StyledToolTip::new(theme, tr(locale, tooltip_key, tooltip_fallback)))
                .into()
        })
        .on_click(move |_, _, _| on_click())
}

fn card(theme: Theme) -> gpui::Div {
    div()
        .rounded(px(12.))
        .bg(rgb(theme.surface2))
        .border_1()
        .border_color(rgb(theme.line))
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
        .h(px(40.))
        .rounded(px(8.))
        .bg(rgb(theme.brand))
        .hover(|s| s.bg(rgb(theme.brand_bright)))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .cursor_pointer()
        .child(fluent_icon(icon_name, "light", 16.))
        .child(label.into())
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
    let filter_items = [
        ("all", tr(locale, "calls.all", "Todas"), "195"),
        ("meetings", tr(locale, "calls.meetings", "Reuniões"), "28"),
        ("missed", tr(locale, "calls.missed", "Perdidas"), "24"),
    ]
    .into_iter()
    .map(|(key, label, count)| {
        let key_owned = key.to_owned();
        let selected = key == active_filter;
        let on_filter = on_filter.clone();
        div()
            .id(SharedString::from(format!("calls-filter-{key}")))
            .h(px(28.))
            .px(px(10.))
            .rounded(px(14.))
            .border_1()
            .border_color(rgb(if selected { theme.brand } else { theme.line }))
            .bg(rgb(if selected {
                theme.surface
            } else {
                theme.background
            }))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.))
            .text_color(rgb(if selected {
                theme.brand_bright
            } else {
                theme.muted
            }))
            .cursor_pointer()
            .child(format!("{label} {count}"))
            .on_click(move |_, _, cx| on_filter(key_owned.clone(), cx))
    });

    let mut children: Vec<gpui::AnyElement> = Vec::new();
    let on_calendar_for_primary = on_calendar.clone();
    let meetings_card = card(theme)
        .h(px(144.))
        .p(px(14.))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .flex()
                .gap(px(12.))
                .child(icon_tile(theme, "VideoRegular", 40.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(tr(locale, "calls.meetings", "Reuniões")),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(17.))
                                .text_color(rgb(theme.muted))
                                .child(tr(
                                    locale,
                                    "meeting.calendarOnly",
                                    "Para iniciar uma reunião, abra o calendário e escolha Reunir agora.",
                                )),
                        ),
                ),
        )
        .child(primary_button(
            theme,
            "calls-open-calendar-card",
            tr(locale, "meeting.openCalendar", "Abrir calendário"),
            "CalendarMonthRegular",
            move |event, window, cx| on_calendar_for_primary(event, window, cx),
        ));
    children.push(meetings_card.into_any_element());

    children.push(
        card(theme)
            .h(px(60.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon_tile(theme, "ClockRegular", 32.))
            .child(
                div()
                    .flex_1()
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
                            .child(tr(locale, "calls.recentRecords", "195 registros recentes")),
                    ),
            )
            .child(
                div()
                    .px(px(8.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .text_size(px(12.))
                    .text_color(rgb(theme.brand_bright))
                    .child("27 h 31 min"),
            )
            .into_any_element(),
    );

    children.push(
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(2.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr(locale, "calls.recentCalls", "Chamadas recentes")),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child("Teams"),
            )
            .into_any_element(),
    );

    children.push(
        div()
            .flex()
            .gap(px(6.))
            .children(filter_items)
            .into_any_element(),
    );

    for (index, call) in CALLS.iter().enumerate() {
        let missed = call.status == "Perdidas";
        if (active_filter == "meetings" && !call.meeting) || (active_filter == "missed" && !missed)
        {
            continue;
        }
        children.push(
            card(theme)
                .h(px(58.))
                .px(px(9.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(36.))
                        .rounded(px(9.))
                        .bg(rgb(if missed { theme.danger } else { theme.surface }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if missed {
                            fluent_icon("CallMissedRegular", "danger", 16.)
                        } else if call.direction == "incoming" {
                            fluent_icon("CallInboundRegular", "brand", 16.)
                        } else {
                            fluent_icon("CallOutboundRegular", "brand", 16.)
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(call.peer),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(theme.muted))
                                        .child(call.timestamp),
                                ),
                        )
                        .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(
                            if call.duration.is_empty() {
                                call.status.to_owned()
                            } else {
                                format!("{} · {}", call.status, call.duration)
                            },
                        )),
                )
                .into_any_element(),
        );
        let _ = index;
    }

    children.push(
        div()
            .id("calls-schedule-next")
            .h(px(40.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface2))
            .hover(|s| s.bg(rgb(theme.background)))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(fluent_icon("CalendarMonthRegular", "light", 16.))
            .child(tr(
                locale,
                "calls.scheduleNext",
                "Programar próxima chamada",
            ))
            .on_click({
                let on_calendar = on_calendar.clone();
                move |event, window, cx| on_calendar(event, window, cx)
            })
            .into_any_element(),
    );

    div()
        .id("calls-tab-content")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .gap(px(12.))
        .p(px(12.))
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
    let today = card(theme)
        .h(px(78.))
        .px(px(14.))
        .mt(px(12.))
        .mx(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(icon_tile(theme, "CalendarMonthRegular", 40.))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(locale, "calls.today", "Agenda de hoje")),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(theme.muted))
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
        let height = if event.has_join { 128. } else { 84. };
        let title = event.title.to_owned();
        card(theme)
            .relative()
            .h(px(height))
            .p(px(12.))
            .child(div().absolute().left(px(12.)).top(px(12.)).child(icon_tile(
                theme,
                "VideoRegular",
                32.,
            )))
            .child(
                div()
                    .ml(px(42.))
                    .h(px(20.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(event.title),
            )
            .child(
                div()
                    .ml(px(42.))
                    .flex()
                    .gap(px(5.))
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(fluent_icon("ClockRegular", "muted", 12.))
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
                    .absolute()
                    .left(px(54.))
                    .right(px(12.))
                    .top(px(58.))
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child(event.detail),
            )
            .when(event.has_join, |el| {
                el.child(
                    div()
                        .id("calls-join-meeting")
                        .absolute()
                        .left(px(12.))
                        .right(px(12.))
                        .bottom(px(12.))
                        .h(px(32.))
                        .rounded(px(8.))
                        .bg(rgb(theme.brand))
                        .hover(|s| s.bg(rgb(theme.brand_bright)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(7.))
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .child(fluent_icon("VideoRegular", "light", 13.))
                        .child(tr(locale, "calls.joinMeeting", "Entrar na reunião"))
                        .on_click({
                            let title = title.clone();
                            let on_join = on_join.clone();
                            move |event, window, cx| on_join(title.clone(), event, window, cx)
                        }),
                )
            })
    });

    let hint = div()
        .px(px(2.))
        .py(px(2.))
        .text_size(px(10.))
        .line_height(px(15.))
        .text_color(rgb(theme.muted))
        .child(tr(
            locale,
            "calls.openEventHint",
            "Abra uma reunião pelo botão de entrada no cartão do evento.",
        ));
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .child(today)
        .child(
            div()
                .id("agenda-events")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .gap(px(8.))
                .p(px(12.))
                .overflow_y_scroll()
                .children(event_cards)
                .child(hint),
        )
        .child(
            div().px(px(12.)).pb(px(12.)).child(
                div()
                    .id("agenda-open-full-calendar")
                    .h(px(40.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.surface2))
                    .hover(|s| s.bg(rgb(theme.background)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .child(fluent_icon("CalendarMonthRegular", "brand", 15.))
                    .child(tr(
                        locale,
                        "calls.fullCalendar",
                        "Abrir calendário completo",
                    ))
                    .child(fluent_icon(
                        "ChevronRightRegular",
                        if theme.is_dark { "muted" } else { "light" },
                        14.,
                    ))
                    .on_click({
                        let on_calendar = on_calendar.clone();
                        move |event, window, cx| on_calendar(event, window, cx)
                    }),
            ),
        )
}

impl Render for CallsSidebar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
