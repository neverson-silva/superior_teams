//! Native menu bar / notification area entry for the GPUI shell.
//!
//! The tray owns only the OS icon and menu. Its actions return to AppRoot as
//! typed intents so navigation and account changes stay in the application
//! layer.

use crate::ui::i18n::{Locale, calendar_month, calendar_weekday, tr, tr_args};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
#[cfg(target_os = "macos")]
use block2::RcBlock;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
#[cfg(target_os = "macos")]
use image::{ImageBuffer, Rgba, RgbaImage};
#[cfg(target_os = "macos")]
use objc2::{rc::Retained, runtime::ProtocolObject};
#[cfg(target_os = "macos")]
use objc2_app_kit::NSAppearanceCustomization;
#[cfg(target_os = "macos")]
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSSystemColorsDidChangeNotification,
    NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
};
#[cfg(target_os = "macos")]
use objc2_foundation::{
    MainThreadMarker, NSNotificationCenter, NSObjectProtocol, NSOperationQueue,
};
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::{collections::HashMap, sync::OnceLock};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrayAction {
    SetPresence(&'static str),
    OpenCalendar,
    OpenCalendarEvent(String),
    NewMessage,
    NewMessageInNewWindow,
    ScheduleMeeting,
    OpenSettings,
    #[cfg(target_os = "macos")]
    RefreshAppearance,
}

pub(crate) struct NativeTray {
    // Keep the icon alive for the lifetime of AppRoot. tray-icon removes the
    // native item when its last handle is dropped.
    _icon: TrayIcon,
    #[cfg(target_os = "macos")]
    presence_badge_visible: bool,
    #[cfg(target_os = "macos")]
    presence_state: &'static str,
    #[cfg(target_os = "macos")]
    appearance_dark: bool,
    #[cfg(target_os = "macos")]
    appearance_observers: Vec<(
        Retained<NSNotificationCenter>,
        Retained<ProtocolObject<dyn NSObjectProtocol>>,
    )>,
    locale: Locale,
    labels: TrayMenuLabels,
    agenda_summary: MenuItem,
    events_menu: Submenu,
    event_count: usize,
    event_items: Vec<(
        MenuItem,
        Option<NaiveDateTime>,
        crate::ui::calendar::CalendarEvent,
    )>,
}

struct TrayMenuLabels {
    presence: Submenu,
    presence_status: [CheckMenuItem; 5],
    no_events: MenuItem,
    all_events: MenuItem,
    new_message: MenuItem,
    new_message_window: MenuItem,
    open_calendar: MenuItem,
    schedule_meeting: MenuItem,
    settings: MenuItem,
}

impl NativeTray {
    pub(crate) fn install(
        locale: Locale,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let (menu, agenda_summary, events_menu, labels) = build_menu(locale)?;
        let icon = app_icon("unknown", false, false)?;
        let on_action = Arc::new(on_action);
        let menu_action = Arc::clone(&on_action);

        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(action) = action_for_id(event.id.as_ref()) {
                menu_action(action);
            }
        }));

        let tray_icon = TrayIconBuilder::new()
            .with_tooltip("Superior Teams")
            .with_icon(icon)
            // The logo and badge are composed in RGBA. The whole image must
            // stay non-template so AppKit cannot discard the presence colors.
            .with_icon_as_template(false)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(true)
            .build()
            .map_err(|error| format!("não foi possível criar a bandeja nativa: {error}"))?;
        let mut tray = Self {
            _icon: tray_icon,
            #[cfg(target_os = "macos")]
            presence_badge_visible: false,
            #[cfg(target_os = "macos")]
            presence_state: "unknown",
            #[cfg(target_os = "macos")]
            appearance_dark: false,
            #[cfg(target_os = "macos")]
            appearance_observers: Vec::new(),
            locale,
            labels,
            agenda_summary,
            events_menu,
            event_count: 0,
            event_items: Vec::new(),
        };
        #[cfg(target_os = "macos")]
        {
            tray.refresh_appearance();
            tray.appearance_observers = appearance_observers(on_action);
        }
        tray.refresh_agenda_summary();
        Ok(tray)
    }

    pub(crate) fn set_tooltip(&self, tooltip: &str) {
        let tooltip = if tooltip.trim().is_empty() {
            "Superior Teams"
        } else {
            tooltip
        };
        let _ = self._icon.set_tooltip(Some(tooltip));
    }

    pub(crate) fn set_presence_state(&mut self, presence: &str, visible: bool) {
        #[cfg(target_os = "macos")]
        {
            let state = menu_bar_presence_key(presence);
            let appearance_dark =
                effective_status_item_is_dark(&self._icon).unwrap_or(self.appearance_dark);
            if self.presence_state == state
                && self.presence_badge_visible == visible
                && self.appearance_dark == appearance_dark
            {
                return;
            }
            if let Err(error) = self.apply_composite_icon(state, visible, appearance_dark) {
                eprintln!("[tray] could not update menu bar icon: {error}");
                return;
            }
            self.presence_badge_visible = visible;
            self.presence_state = state;
            self.appearance_dark = appearance_dark;
        }

        #[cfg(not(target_os = "macos"))]
        let _ = (presence, visible);
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn refresh_appearance(&mut self) {
        let appearance_dark =
            effective_status_item_is_dark(&self._icon).unwrap_or(self.appearance_dark);
        if appearance_dark == self.appearance_dark {
            return;
        }
        if let Err(error) = self.apply_composite_icon(
            self.presence_state,
            self.presence_badge_visible,
            appearance_dark,
        ) {
            eprintln!("[tray] could not adapt menu bar icon appearance: {error}");
            return;
        }
        self.appearance_dark = appearance_dark;
    }

    #[cfg(target_os = "macos")]
    fn apply_composite_icon(
        &self,
        state: &'static str,
        visible: bool,
        appearance_dark: bool,
    ) -> Result<(), String> {
        let icon = app_icon(state, visible, appearance_dark)?;
        self._icon
            .set_icon_with_as_template(Some(icon), false)
            .map_err(|error| format!("não foi possível atualizar o ícone do status item: {error}"))
    }

    pub(crate) fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
        self.labels
            .presence
            .set_text(tr(locale, "top-bar.presence.available", "Available"));
        for (item, key, fallback) in [
            (
                &self.labels.presence_status[0],
                "top-bar.presence.available",
                "Available",
            ),
            (
                &self.labels.presence_status[1],
                "top-bar.presence.busy",
                "Busy",
            ),
            (
                &self.labels.presence_status[2],
                "top-bar.presence.dnd",
                "Do not disturb",
            ),
            (
                &self.labels.presence_status[3],
                "top-bar.presence.away",
                "Away",
            ),
            (
                &self.labels.presence_status[4],
                "top-bar.presence.offline",
                "Appear offline",
            ),
        ] {
            item.set_text(tr(locale, key, fallback));
        }
        self.labels.no_events.set_text(tr(
            locale,
            "native-tray.noUpcomingEvents",
            "No upcoming events",
        ));
        self.labels
            .all_events
            .set_text(tr(locale, "native-tray.allEvents", "All events"));
        self.labels
            .new_message
            .set_text(tr(locale, "chat-list.newMessage", "New message"));
        self.labels.new_message_window.set_text(tr(
            locale,
            "chat-list.newMessageWindow",
            "New message in a new window",
        ));
        self.labels
            .open_calendar
            .set_text(tr(locale, "meeting.openCalendar", "Open calendar"));
        self.labels.schedule_meeting.set_text(tr(
            locale,
            "native-tray.scheduleMeeting",
            "Schedule a meeting",
        ));
        self.labels
            .settings
            .set_text(tr(locale, "app-rail.settings", "Settings"));
        self.events_menu
            .set_text(tr(locale, "native-tray.events", "Upcoming events"));
        for (item, starts_at, event) in &self.event_items {
            item.set_text(event_menu_label(
                event,
                *starts_at,
                Local::now().date_naive(),
                locale,
            ));
        }
        self.refresh_agenda_summary();
    }

    pub(crate) fn set_upcoming_events(
        &mut self,
        events: &[crate::ui::calendar::CalendarEvent],
        locale: crate::ui::i18n::Locale,
    ) {
        if self.locale != locale {
            self.set_locale(locale);
        }
        let today = Local::now().date_naive();
        let now = Local::now().naive_local();
        let mut upcoming = events
            .iter()
            .filter(|event| !event.cancelled && event.event_date >= today)
            .filter_map(|event| {
                let starts_at = event_start(event);
                let is_relevant = event.all_day && event.event_date == today
                    || starts_at.is_some_and(|starts_at| starts_at >= now);
                is_relevant.then_some((starts_at, event))
            })
            .collect::<Vec<_>>();
        upcoming.sort_by(|(left, left_event), (right, right_event)| {
            left.cmp(right)
                .then_with(|| left_event.title.cmp(&right_event.title))
        });

        self.event_count = upcoming.len();
        self.event_items.clear();

        for index in (0..self.events_menu.items().len()).rev() {
            self.events_menu.remove_at(index);
        }
        if upcoming.is_empty() {
            let _ = self.events_menu.append(&self.labels.no_events);
        } else {
            for (starts_at, event) in upcoming.into_iter().take(8) {
                let id = format!(
                    "tray_event_{}",
                    URL_SAFE_NO_PAD.encode(event.event_id.as_bytes())
                );
                let label = event_menu_label(event, starts_at, today, locale);
                let item = MenuItem::with_id(id, label, true, None);
                let _ = self.events_menu.append(&item);
                self.event_items.push((item, starts_at, event.clone()));
            }
        }
        let _ = self.events_menu.append(&PredefinedMenuItem::separator());
        let _ = self.events_menu.append(&self.labels.all_events);
        self.refresh_agenda_summary();
    }

    fn refresh_agenda_summary(&self) {
        let today = Local::now().date_naive();
        let month = calendar_month(self.locale, today.month(), false);
        let day = today.day().to_string();
        let date = tr_args(
            self.locale,
            "native-tray.todayDate",
            "{month} {day}",
            [("month", month), ("day", day.as_str())],
        );
        let (key, fallback) = match self.event_count {
            0 => ("native-tray.agendaNone", "{date} · no upcoming events"),
            1 => ("native-tray.agendaOne", "{date} · {count} upcoming event"),
            _ => ("native-tray.agendaMany", "{date} · {count} upcoming events"),
        };
        let count = self.event_count.to_string();
        let label = tr_args(
            self.locale,
            key,
            fallback,
            [("date", date.as_ref()), ("count", count.as_str())],
        );
        self.agenda_summary.set_text(label);
    }
}

fn build_menu(locale: Locale) -> Result<(Menu, MenuItem, Submenu, TrayMenuLabels), String> {
    let available = CheckMenuItem::with_id(
        "tray_presence_available",
        tr(locale, "top-bar.presence.available", "Available").to_string(),
        true,
        true,
        None,
    );
    let busy = CheckMenuItem::with_id(
        "tray_presence_busy",
        tr(locale, "top-bar.presence.busy", "Busy").to_string(),
        true,
        false,
        None,
    );
    let dnd = CheckMenuItem::with_id(
        "tray_presence_dnd",
        tr(locale, "top-bar.presence.dnd", "Do not disturb").to_string(),
        true,
        false,
        None,
    );
    let away = CheckMenuItem::with_id(
        "tray_presence_away",
        tr(locale, "top-bar.presence.away", "Away").to_string(),
        true,
        false,
        None,
    );
    let offline = CheckMenuItem::with_id(
        "tray_presence_offline",
        tr(locale, "top-bar.presence.offline", "Appear offline").to_string(),
        true,
        false,
        None,
    );
    let presence = Submenu::with_id_and_items(
        "tray_presence",
        tr(locale, "top-bar.presence.available", "Available").to_string(),
        true,
        &[&available, &busy, &dnd, &away, &offline],
    )
    .map_err(|error| format!("não foi possível montar o menu de presença: {error}"))?;

    let agenda_summary = MenuItem::new("", false, None);
    let no_events = MenuItem::new(
        tr(locale, "native-tray.noUpcomingEvents", "No upcoming events").to_string(),
        false,
        None,
    );
    let all_events = MenuItem::with_id(
        "tray_open_all_events",
        tr(locale, "native-tray.allEvents", "All events").to_string(),
        true,
        None,
    );
    let events = Submenu::with_id_and_items(
        "tray_events",
        tr(locale, "native-tray.events", "Upcoming events").to_string(),
        true,
        &[&no_events, &PredefinedMenuItem::separator(), &all_events],
    )
    .map_err(|error| format!("não foi possível montar o menu da agenda: {error}"))?;

    let new_message = MenuItem::with_id(
        "tray_new_message",
        tr(locale, "chat-list.newMessage", "New message").to_string(),
        true,
        None,
    );
    let new_message_window = MenuItem::with_id(
        "tray_new_message_window",
        tr(
            locale,
            "chat-list.newMessageWindow",
            "New message in a new window",
        )
        .to_string(),
        true,
        None,
    );
    let open_calendar = MenuItem::with_id(
        "tray_open_calendar",
        tr(locale, "meeting.openCalendar", "Open calendar").to_string(),
        true,
        None,
    );
    let schedule_meeting = MenuItem::with_id(
        "tray_schedule_meeting",
        tr(locale, "native-tray.scheduleMeeting", "Schedule a meeting").to_string(),
        true,
        None,
    );
    let settings = MenuItem::with_id(
        "tray_open_settings",
        tr(locale, "app-rail.settings", "Settings").to_string(),
        true,
        None,
    );
    let menu = Menu::with_items(&[
        &presence,
        &PredefinedMenuItem::separator(),
        &agenda_summary,
        &events,
        &PredefinedMenuItem::separator(),
        &new_message,
        &new_message_window,
        &open_calendar,
        &schedule_meeting,
        &settings,
    ])
    .map_err(|error| format!("não foi possível montar o menu da bandeja: {error}"))?;
    let labels = TrayMenuLabels {
        presence,
        presence_status: [available, busy, dnd, away, offline],
        no_events,
        all_events,
        new_message,
        new_message_window,
        open_calendar,
        schedule_meeting,
        settings,
    };
    Ok((menu, agenda_summary, events, labels))
}

fn action_for_id(id: &str) -> Option<TrayAction> {
    if let Some(encoded_event_id) = id.strip_prefix("tray_event_") {
        let event_id = URL_SAFE_NO_PAD
            .decode(encoded_event_id)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())?;
        return Some(TrayAction::OpenCalendarEvent(event_id));
    }
    match id {
        "tray_presence_available" => Some(TrayAction::SetPresence("available")),
        "tray_presence_busy" => Some(TrayAction::SetPresence("busy")),
        "tray_presence_dnd" => Some(TrayAction::SetPresence("doNotDisturb")),
        "tray_presence_away" => Some(TrayAction::SetPresence("away")),
        "tray_presence_offline" => Some(TrayAction::SetPresence("offline")),
        "tray_open_all_events" | "tray_open_calendar" => Some(TrayAction::OpenCalendar),
        "tray_new_message" => Some(TrayAction::NewMessage),
        "tray_new_message_window" => Some(TrayAction::NewMessageInNewWindow),
        "tray_schedule_meeting" => Some(TrayAction::ScheduleMeeting),
        "tray_open_settings" => Some(TrayAction::OpenSettings),
        _ => None,
    }
}

fn event_start(event: &crate::ui::calendar::CalendarEvent) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(&event.account_starts_at, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .or_else(|| {
            chrono::DateTime::parse_from_rfc3339(&event.account_starts_at)
                .ok()
                .map(|value| value.with_timezone(&Local).naive_local())
        })
        .or_else(|| {
            if event.start_time.is_empty() {
                event.event_date.and_hms_opt(0, 0, 0)
            } else {
                NaiveDateTime::parse_from_str(
                    &format!("{} {}", event.event_date, event.start_time),
                    "%Y-%m-%d %H:%M",
                )
                .ok()
            }
        })
}

fn event_menu_label(
    event: &crate::ui::calendar::CalendarEvent,
    starts_at: Option<NaiveDateTime>,
    today: NaiveDate,
    locale: crate::ui::i18n::Locale,
) -> String {
    let when = if event.all_day {
        let date = localized_today_label(locale, event.event_date);
        tr_args(
            locale,
            "native-tray.eventAllDay",
            "{date} · all day",
            [("date", date.as_str())],
        )
        .to_string()
    } else {
        let time = starts_at
            .map(|value| value.format("%H:%M").to_string())
            .filter(|value| value != "00:00")
            .unwrap_or_else(|| event.start_time.clone());
        if event.event_date == today {
            tr_args(
                locale,
                "native-tray.eventTodayTime",
                "Today · {time}",
                [("time", time.as_str())],
            )
            .to_string()
        } else {
            let date = short_date(event.event_date, locale);
            tr_args(
                locale,
                "native-tray.eventDateTime",
                "{date} · {time}",
                [("date", date.as_str()), ("time", time.as_str())],
            )
            .to_string()
        }
    };
    let title = event.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = title.chars().take(70).collect::<String>();
    tr_args(
        locale,
        "native-tray.eventTitle",
        "{when} · {title}",
        [("when", when.as_str()), ("title", title.as_str())],
    )
    .to_string()
}

fn short_date(date: NaiveDate, locale: crate::ui::i18n::Locale) -> String {
    let sunday_index = date.weekday().num_days_from_sunday() as usize;
    let weekday = calendar_weekday(locale, sunday_index, true);
    format!("{weekday} {}", date.format("%d/%m"))
}

fn localized_today_label(locale: Locale, date: NaiveDate) -> String {
    let day = date.day().to_string();
    let month = calendar_month(locale, date.month(), false);
    tr_args(
        locale,
        "native-tray.todayDate",
        "{month} {day}",
        [("month", month), ("day", day.as_str())],
    )
    .to_string()
}

#[cfg(target_os = "macos")]
fn app_icon(state: &str, presence_visible: bool, appearance_dark: bool) -> Result<Icon, String> {
    let rgba = render_menu_bar_icon(state, presence_visible, appearance_dark)?;
    Icon::from_rgba(rgba.into_raw(), 36, 36)
        .map_err(|error| format!("não foi possível preparar o ícone da bandeja: {error}"))
}

#[cfg(not(target_os = "macos"))]
fn app_icon(_state: &str, _presence_visible: bool, _appearance_dark: bool) -> Result<Icon, String> {
    let image = image::load_from_memory(include_bytes!("../../assets/app-icon.png"))
        .map_err(|error| format!("não foi possível carregar o ícone da bandeja: {error}"))?;
    let image = image.resize_exact(18, 18, image::imageops::FilterType::Lanczos3);
    Icon::from_rgba(image.into_rgba8().into_raw(), 18, 18)
        .map_err(|error| format!("não foi possível preparar o ícone da bandeja: {error}"))
}

#[cfg(target_os = "macos")]
fn effective_status_item_is_dark(tray: &TrayIcon) -> Result<bool, String> {
    let mtm = MainThreadMarker::new().ok_or("a bandeja precisa ser configurada na main thread")?;
    let status_item = tray
        .ns_status_item()
        .ok_or("NSStatusItem ausente depois da criação do tray")?;
    let button = status_item
        .button(mtm)
        .ok_or("NSStatusBarButton ausente depois da criação do tray")?;
    let appearance_name = button.effectiveAppearance().name().to_string();
    Ok(appearance_name.to_ascii_lowercase().contains("dark"))
}

#[cfg(target_os = "macos")]
fn appearance_observers(
    on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
) -> Vec<(
    Retained<NSNotificationCenter>,
    Retained<ProtocolObject<dyn NSObjectProtocol>>,
)> {
    let queue = NSOperationQueue::mainQueue();
    let default_center = NSNotificationCenter::defaultCenter();
    let mut observers = Vec::with_capacity(3);
    let default_notifications = unsafe {
        [
            NSSystemColorsDidChangeNotification,
            NSApplicationDidChangeScreenParametersNotification,
        ]
    };
    for name in default_notifications {
        let callback = Arc::clone(&on_action);
        let block = RcBlock::new(move |_| callback(TrayAction::RefreshAppearance));
        let token = unsafe {
            default_center.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&queue),
                &block,
            )
        };
        observers.push((default_center.clone(), token));
    }

    // Space changes can move the status item onto a menu bar with a different
    // effective appearance, so observe the notification on NSWorkspace's center.
    let workspace_center = NSWorkspace::sharedWorkspace().notificationCenter();
    let block = RcBlock::new(move |_| on_action(TrayAction::RefreshAppearance));
    let token = unsafe {
        workspace_center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceActiveSpaceDidChangeNotification),
            None,
            Some(&queue),
            &block,
        )
    };
    observers.push((workspace_center, token));
    observers
}

#[cfg(target_os = "macos")]
fn render_menu_bar_icon(
    state: &str,
    presence_visible: bool,
    appearance_dark: bool,
) -> Result<RgbaImage, String> {
    let foreground = if appearance_dark {
        [255, 255, 255]
    } else {
        [0, 0, 0]
    };
    let mut image = menu_bar_mark(presence_visible, foreground);
    if presence_visible {
        let badge = presence_badge_image(state)?;
        image::imageops::overlay(&mut image, badge, 18, 18);
    }
    Ok(image)
}

#[cfg(target_os = "macos")]
impl Drop for NativeTray {
    fn drop(&mut self) {
        for (center, token) in self.appearance_observers.drain(..) {
            unsafe { center.removeObserver(token.as_ref()) };
        }
    }
}

#[cfg(target_os = "macos")]
fn menu_bar_mark(with_presence_cutout: bool, foreground: [u8; 3]) -> RgbaImage {
    const WIDTH: u32 = 36;
    const HEIGHT: u32 = 36;
    const SUBPIXEL_SAMPLES: u32 = 4;
    let mut image = ImageBuffer::from_pixel(WIDTH, HEIGHT, Rgba([0, 0, 0, 0]));
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let mut covered = 0_u32;
            for sy in 0..SUBPIXEL_SAMPLES {
                for sx in 0..SUBPIXEL_SAMPLES {
                    let logical_x = (x as f32 + (sx as f32 + 0.5) / SUBPIXEL_SAMPLES as f32) / 2.0;
                    let logical_y = (y as f32 + (sy as f32 + 0.5) / SUBPIXEL_SAMPLES as f32) / 2.0;
                    covered += u32::from(logo_mask_contains(
                        logical_x,
                        logical_y,
                        with_presence_cutout,
                    ));
                }
            }
            if covered != 0 {
                let alpha = (covered * 255 / SUBPIXEL_SAMPLES.pow(2)) as u8;
                image.put_pixel(
                    x,
                    y,
                    Rgba([foreground[0], foreground[1], foreground[2], alpha]),
                );
            }
        }
    }
    image
}

#[cfg(target_os = "macos")]
fn logo_mask_contains(x: f32, y: f32, with_presence_cutout: bool) -> bool {
    let heads = circle_contains(x, y, 12.3, 3.8, 2.45) || circle_contains(x, y, 15.8, 6.2, 1.55);
    let people = rounded_rect_contains(x, y, 9.0, 6.4, 8.4, 7.1, 2.5)
        || rounded_rect_contains(x, y, 13.3, 8.5, 4.3, 4.9, 1.8);
    let monogram_tile = rounded_rect_contains(x, y, 0.8, 7.0, 10.8, 9.5, 1.45);
    let letter_s = polyline_contains(
        x,
        y,
        &[
            (4.75, 9.15),
            (2.55, 9.15),
            (2.15, 9.55),
            (2.15, 10.45),
            (2.55, 10.85),
            (4.25, 10.85),
            (4.75, 11.3),
            (4.75, 12.1),
            (4.3, 12.55),
            (2.0, 12.55),
        ],
        0.82,
    );
    let letter_t = segment_contains(x, y, 5.45, 9.2, 8.9, 9.2, 0.82)
        || segment_contains(x, y, 7.17, 9.2, 7.17, 12.55, 0.82);
    // The 9 pt badge needs a 0.55 pt optical gap from the logo mark.
    let in_badge_clearance = with_presence_cutout && circle_contains(x, y, 13.5, 13.5, 5.05);
    (heads || people || monogram_tile) && !letter_s && !letter_t && !in_badge_clearance
}

#[cfg(target_os = "macos")]
fn presence_badge_image(state: &str) -> Result<&'static RgbaImage, String> {
    static BADGES: OnceLock<HashMap<&'static str, Result<RgbaImage, String>>> = OnceLock::new();
    let state = menu_bar_presence_key(state);
    let badges = BADGES.get_or_init(|| {
        [
            "online",
            "busy",
            "dnd",
            "away",
            "offline",
            "out-of-office",
            "unknown",
        ]
        .into_iter()
        .map(|state| (state, render_presence_badge_image(state)))
        .collect()
    });
    match badges.get(state) {
        Some(Ok(image)) => Ok(image),
        Some(Err(error)) => Err(error.clone()),
        None => Err(format!("estado de presença desconhecido: {state}")),
    }
}

#[cfg(target_os = "macos")]
fn menu_bar_presence_key(presence: &str) -> &'static str {
    match crate::ui::chat::normalize_presence_state(presence) {
        "online" | "out-of-office-available" => "online",
        "busy" => "busy",
        "dnd" => "dnd",
        "away" => "away",
        "offline" => "offline",
        "out-of-office" | "out-of-office-in-call" => "out-of-office",
        _ => "unknown",
    }
}

#[cfg(target_os = "macos")]
fn render_presence_badge_image(state: &str) -> Result<RgbaImage, String> {
    // A 9 pt badge at 2x scale, composited at the bottom-right of the
    // 18 pt status icon. The mark and badge therefore share one Retina canvas.
    const WIDTH: u32 = 18;
    const HEIGHT: u32 = 18;
    let (asset, source_size, color, filled) = match state {
        "online" => (
            include_bytes!("../../assets/fluent/PresenceAvailable10Filled-mask.svg").as_slice(),
            10.0,
            [62, 184, 56],
            true,
        ),
        "busy" => (
            include_bytes!("../../assets/fluent/PresenceBusy10Filled-mask.svg").as_slice(),
            10.0,
            [209, 53, 56],
            true,
        ),
        "dnd" => (
            include_bytes!("../../assets/fluent/PresenceDnd10Filled-mask.svg").as_slice(),
            10.0,
            [209, 53, 56],
            true,
        ),
        "away" => (
            include_bytes!("../../assets/fluent/PresenceAway10Filled-mask.svg").as_slice(),
            10.0,
            [221, 167, 43],
            true,
        ),
        "offline" => (
            include_bytes!("../../assets/fluent/PresenceOffline10Regular-mask.svg").as_slice(),
            10.0,
            [119, 119, 125],
            false,
        ),
        "out-of-office" => (
            include_bytes!("../../assets/fluent/PresenceOof16Regular-mask.svg").as_slice(),
            16.0,
            [145, 128, 232],
            false,
        ),
        _ => (
            include_bytes!("../../assets/fluent/PresenceUnknown10Regular-mask.svg").as_slice(),
            10.0,
            [119, 119, 125],
            false,
        ),
    };
    let tree = resvg::usvg::Tree::from_data(asset, &resvg::usvg::Options::default())
        .map_err(|error| format!("não foi possível abrir a máscara Fluent de presença: {error}"))?;
    let mut mask = resvg::tiny_skia::Pixmap::new(WIDTH, HEIGHT)
        .ok_or("não foi possível alocar a máscara do badge de presença")?;
    let scale = WIDTH as f32 / source_size;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut mask.as_mut(),
    );

    let mut image = ImageBuffer::from_pixel(WIDTH, HEIGHT, Rgba([0, 0, 0, 0]));
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let mask_alpha = mask.data()[((y * WIDTH + x) * 4 + 3) as usize];
            let circle_alpha = if filled {
                circle_coverage_in_mask_viewbox(x, y, WIDTH, source_size)
            } else {
                0
            };
            let hole_alpha = circle_alpha.saturating_sub(mask_alpha);
            let alpha = mask_alpha.saturating_add(hole_alpha);
            if alpha != 0 {
                let white = [255_u8; 3];
                let rgb: [u8; 3] = std::array::from_fn(|channel| {
                    ((color[channel] as u32 * mask_alpha as u32
                        + white[channel] as u32 * hole_alpha as u32)
                        / alpha as u32) as u8
                });
                image.put_pixel(x, y, Rgba([rgb[0], rgb[1], rgb[2], alpha]));
            }
        }
    }
    Ok(image)
}

#[cfg(target_os = "macos")]
fn circle_coverage_in_mask_viewbox(x: u32, y: u32, pixels: u32, viewbox_size: f32) -> u8 {
    const SAMPLES: u32 = 4;
    let mut covered = 0_u32;
    for sy in 0..SAMPLES {
        for sx in 0..SAMPLES {
            let point_x =
                (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * viewbox_size / pixels as f32;
            let point_y =
                (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * viewbox_size / pixels as f32;
            covered += u32::from(circle_contains(
                point_x,
                point_y,
                viewbox_size / 2.0,
                viewbox_size / 2.0,
                viewbox_size / 2.0,
            ));
        }
    }
    (covered * 255 / SAMPLES.pow(2)) as u8
}

#[cfg(target_os = "macos")]
fn circle_contains(x: f32, y: f32, cx: f32, cy: f32, radius: f32) -> bool {
    (x - cx).powi(2) + (y - cy).powi(2) <= radius.powi(2)
}

#[cfg(target_os = "macos")]
fn rounded_rect_contains(
    x: f32,
    y: f32,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    radius: f32,
) -> bool {
    if x < left || y < top || x > left + width || y > top + height {
        return false;
    }
    let nearest_x = x.clamp(left + radius, left + width - radius);
    let nearest_y = y.clamp(top + radius, top + height - radius);
    (x - nearest_x).powi(2) + (y - nearest_y).powi(2) <= radius.powi(2)
}

#[cfg(target_os = "macos")]
fn segment_contains(x: f32, y: f32, x1: f32, y1: f32, x2: f32, y2: f32, width: f32) -> bool {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let length_squared = dx * dx + dy * dy;
    let projection = (((x - x1) * dx + (y - y1) * dy) / length_squared).clamp(0.0, 1.0);
    let nearest_x = x1 + projection * dx;
    let nearest_y = y1 + projection * dy;
    circle_contains(x, y, nearest_x, nearest_y, width / 2.0)
}

#[cfg(target_os = "macos")]
fn polyline_contains(x: f32, y: f32, points: &[(f32, f32)], width: f32) -> bool {
    points
        .windows(2)
        .any(|pair| segment_contains(x, y, pair[0].0, pair[0].1, pair[1].0, pair[1].1, width))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::{menu_bar_mark, menu_bar_presence_key, presence_badge_image, render_menu_bar_icon};

    #[test]
    fn maps_realtime_presence_to_the_supported_menu_bar_badges() {
        for (input, expected) in [
            ("Available", "online"),
            ("Busy", "busy"),
            ("DoNotDisturb", "dnd"),
            ("Away", "away"),
            ("BeRightBack", "away"),
            ("AvailableIdle", "away"),
            ("Offline", "offline"),
            ("OffWork", "offline"),
            ("InACall", "busy"),
            ("InAMeeting", "busy"),
            ("Presenting", "dnd"),
            ("Focusing", "dnd"),
            ("OutOfOffice", "out-of-office"),
            ("PresenceUnknown", "unknown"),
        ] {
            assert_eq!(menu_bar_presence_key(input), expected, "{input}");
        }
    }

    #[test]
    fn menu_bar_logo_is_two_x_and_clears_space_for_the_badge() {
        let full = menu_bar_mark(false, [255, 255, 255]);
        let cutout = menu_bar_mark(true, [255, 255, 255]);
        assert_eq!(full.dimensions(), (36, 36));
        assert_eq!(cutout.dimensions(), (36, 36));
        assert!(full.get_pixel(27, 23).0[3] > 0);
        assert_eq!(cutout.get_pixel(27, 23).0[3], 0);
        assert!(!super::logo_mask_contains(13.5, 8.7, true));
    }

    #[test]
    fn status_badges_are_cached_at_two_x_scale_for_nine_logical_points() {
        for state in [
            "online",
            "busy",
            "dnd",
            "away",
            "offline",
            "out-of-office",
            "unknown",
        ] {
            let image = presence_badge_image(state).unwrap();
            assert_eq!(image.dimensions(), (18, 18), "{state}");
        }
        assert_ne!(
            presence_badge_image("online").unwrap(),
            presence_badge_image("busy").unwrap()
        );
    }

    #[test]
    fn fluent_badges_keep_semantic_colors_and_white_glyphs() {
        for (state, color, has_white_glyph) in [
            ("online", [62, 184, 56], true),
            ("busy", [209, 53, 56], false),
            ("dnd", [209, 53, 56], true),
            ("away", [221, 167, 43], true),
            ("offline", [119, 119, 125], false),
            ("out-of-office", [145, 128, 232], false),
            ("unknown", [119, 119, 125], false),
        ] {
            let image = presence_badge_image(state).unwrap();
            assert!(
                image
                    .pixels()
                    .any(|pixel| pixel.0[0..3] == color && pixel.0[3] > 0),
                "{state} lost its semantic color"
            );
            if has_white_glyph {
                assert!(
                    image
                        .pixels()
                        .any(|pixel| { pixel.0[0..3] == [255, 255, 255] && pixel.0[3] > 0 }),
                    "{state} lost its white Fluent glyph"
                );
            }
        }
    }

    #[test]
    fn composed_icon_keeps_adaptive_logo_and_colored_badge_separate() {
        let dark = render_menu_bar_icon("online", true, true).unwrap();
        let light = render_menu_bar_icon("online", true, false).unwrap();
        assert_eq!(dark.dimensions(), (36, 36));
        assert_eq!(light.dimensions(), (36, 36));
        assert!(dark.pixels().any(|pixel| pixel.0 == [255, 255, 255, 255]));
        assert!(light.pixels().any(|pixel| pixel.0 == [0, 0, 0, 255]));
        assert!(
            dark.pixels()
                .any(|pixel| { pixel.0[0..3] == [62, 184, 56] && pixel.0[3] > 0 })
        );
        assert!(
            dark.pixels()
                .any(|pixel| { pixel.0[0..3] == [255, 255, 255] && pixel.0[3] > 0 })
        );
    }
}
