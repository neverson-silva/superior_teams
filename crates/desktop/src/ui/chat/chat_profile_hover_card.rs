use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr, tr_args},
    theme::Theme,
};
use chrono::{DateTime, Datelike, Days, Local, NaiveTime, TimeZone, Utc};
use gpui::{
    Animation, AnimationExt, Context, FocusHandle, ImageSource, KeyDownEvent, MouseButton,
    ObjectFit, Render, SharedString, Window, div, ease_out_quint, img, prelude::*, px, rgb,
};
use serde_json::Value;
use std::{path::PathBuf, rc::Rc, sync::Arc, time::Duration};

pub(super) const PROFILE_HOVER_HEADER_HEIGHT: f32 = 151.;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoverProfile {
    pub id: String,
    pub conversation_id: String,
    pub chat_title: String,
    pub display_name: String,
    pub initials: String,
    pub tint: u32,
    pub photo: Option<Arc<str>>,
    pub presence: String,
    pub presence_text: String,
    pub last_seen_text: String,
    pub busy_until_text: String,
    pub working_hours_text: String,
    pub department: String,
    pub job_title: String,
    pub email: String,
    pub local_time: String,
    pub local_time_label: String,
    pub status_message: String,
    pub out_of_office_message: String,
    pub work_location: String,
    pub out_of_office: bool,
    pub manager_name: String,
    pub manager_title: String,
    pub direct_reports: Vec<(String, String)>,
}

pub(crate) fn profile_schedule_labels(
    locale: Locale,
    presence: &str,
    last_seen_at: Option<u64>,
    details: Option<&Value>,
) -> (String, String, String, String) {
    let now = Utc::now();
    let schedule = details.and_then(|value| value.get("schedule"));
    let working_hours = schedule.and_then(|value| value.get("workingHours"));
    let time_zone_name = working_hours
        .and_then(|hours| hours.get("timeZone"))
        .and_then(Value::as_str);
    let time_zone = time_zone_name
        .and_then(crate::calendar_timezone::normalize_windows_time_zone)
        .or_else(|| time_zone_name.and_then(|name| name.parse::<chrono_tz::Tz>().ok()));

    let last_seen = last_seen_at
        .filter(|timestamp| *timestamp <= now.timestamp_millis().max(0) as u64)
        .filter(|_| {
            matches!(
                presence,
                "away"
                    | "be-right-back"
                    | "offline"
                    | "appear-offline"
                    | "inactive"
                    | "available-idle"
            )
        })
        .map(|timestamp| last_seen_label(locale, now.timestamp_millis().max(0) as u64 - timestamp));
    let available_at = schedule
        .and_then(|schedule| profile_busy_until(schedule, now))
        .map(|timestamp| DateTime::<Utc>::from_timestamp_millis(timestamp as i64))
        .flatten()
        .or_else(|| {
            matches!(
                presence,
                "away" | "be-right-back" | "offline" | "appear-offline" | "inactive"
            )
            .then_some(now)
        })
        .and_then(|candidate| {
            working_hours
                .and_then(|hours| next_working_time(candidate, hours, time_zone))
                .or(Some(candidate))
        })
        .filter(|available_at| *available_at > now)
        .map(|available_at| {
            available_at_label(
                locale,
                available_at.timestamp_millis().max(0) as u64,
                time_zone,
            )
        });
    let summary = match (last_seen, available_at) {
        (Some(last_seen), Some(available)) => format!("{last_seen} • {available}"),
        (Some(last_seen), None) => last_seen,
        (None, Some(available)) => available,
        (None, None) => String::new(),
    };

    let working_hours_text = working_hours
        .and_then(|hours| {
            let start = hours.get("startTime")?.as_str()?;
            let end = hours.get("endTime")?.as_str()?;
            let start = start.get(..5).unwrap_or(start);
            let end = end.get(..5).unwrap_or(end);
            Some(
                tr_args(
                    locale,
                    "profile-hover.workingHours",
                    "Horário de trabalho: {start}–{end}",
                    [("start", start), ("end", end)],
                )
                .to_string(),
            )
        })
        .unwrap_or_default();

    let local_time = time_zone
        .map(|zone| now.with_timezone(&zone).format("%H:%M").to_string())
        .unwrap_or_default();
    let local_time_label = if local_time.is_empty() {
        String::new()
    } else {
        tr(
            locale,
            "profile-hover.localTime",
            "{time} · Seu horário local",
        )
        .replace("{time}", &local_time)
        .to_string()
    };

    (summary, working_hours_text, local_time, local_time_label)
}

fn profile_busy_until(schedule: &Value, now: DateTime<Utc>) -> Option<u64> {
    let mut periods = schedule
        .get("conflicts")
        .and_then(Value::as_array)?
        .iter()
        .filter(|item| {
            item.get("status")
                .and_then(Value::as_str)
                .is_some_and(|status| {
                    matches!(status.to_ascii_lowercase().as_str(), "busy" | "oof")
                })
        })
        .filter_map(|item| {
            let start = schedule_instant(item.get("startsAt")?.as_str()?)?;
            let end = schedule_instant(item.get("endsAt")?.as_str()?)?;
            (end > start && end > now).then_some((start, end))
        })
        .collect::<Vec<_>>();
    periods.sort_unstable_by_key(|(start, _)| *start);
    let mut busy_until = now;
    for (start, end) in periods {
        if start > busy_until {
            break;
        }
        if end > busy_until {
            busy_until = end;
        }
    }
    (busy_until > now).then_some(busy_until.timestamp_millis().max(0) as u64)
}

fn schedule_instant(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| date.with_timezone(&Utc))
}

fn next_working_time(
    candidate: DateTime<Utc>,
    working_hours: &Value,
    time_zone: Option<chrono_tz::Tz>,
) -> Option<DateTime<Utc>> {
    let time_zone = time_zone?;
    let start = parse_work_time(working_hours.get("startTime")?.as_str()?)?;
    let end = parse_work_time(working_hours.get("endTime")?.as_str()?)?;
    if end <= start {
        return None;
    }
    let work_days = working_hours
        .get("daysOfWeek")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .map(|day| day.to_ascii_lowercase())
        .collect::<std::collections::HashSet<_>>();
    if work_days.is_empty() {
        return None;
    }
    let local_candidate = candidate.with_timezone(&time_zone);
    let current_date = local_candidate.date_naive();
    for offset in 0..14 {
        let date = current_date.checked_add_days(Days::new(offset))?;
        let day_name = match date.weekday() {
            chrono::Weekday::Mon => "monday",
            chrono::Weekday::Tue => "tuesday",
            chrono::Weekday::Wed => "wednesday",
            chrono::Weekday::Thu => "thursday",
            chrono::Weekday::Fri => "friday",
            chrono::Weekday::Sat => "saturday",
            chrono::Weekday::Sun => "sunday",
        };
        if !work_days.iter().any(|day| day == day_name) {
            continue;
        }
        let local_start = date.and_time(start);
        let local_end = date.and_time(end);
        if offset == 0 {
            let local_now = local_candidate.naive_local();
            if local_now < local_start {
                return time_zone
                    .from_local_datetime(&local_start)
                    .earliest()
                    .map(|value| value.with_timezone(&Utc));
            }
            if local_now < local_end {
                return Some(candidate);
            }
            continue;
        }
        if let Some(start) = time_zone.from_local_datetime(&local_start).earliest() {
            return Some(start.with_timezone(&Utc));
        }
    }
    None
}

fn parse_work_time(value: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(value, "%H:%M:%S%.f")
        .or_else(|_| NaiveTime::parse_from_str(value, "%H:%M"))
        .ok()
}

fn last_seen_label(locale: Locale, elapsed_ms: u64) -> String {
    let minutes = elapsed_ms / 60_000;
    let hours = elapsed_ms / 3_600_000;
    let days = elapsed_ms / 86_400_000;
    let (amount, unit) = if days > 0 {
        (days, "day")
    } else if hours > 0 {
        (hours, "hour")
    } else if minutes > 0 {
        (minutes, "minute")
    } else {
        (0, "now")
    };
    let key = match unit {
        "now" => "profile-hover.lastSeenNow",
        "minute" => "profile-hover.lastSeenMinutesAgo",
        "hour" => "profile-hover.lastSeenHoursAgo",
        _ => "profile-hover.lastSeenDaysAgo",
    };
    let fallback = match unit {
        "now" => "Visto por último agora mesmo",
        "minute" => "Visto por último há {amount} min",
        "hour" => "Visto por último há {amount} h",
        _ => "Visto por último há {amount} d",
    };
    if unit == "now" {
        tr(locale, key, fallback).to_string()
    } else {
        let amount = amount.to_string();
        tr_args(locale, key, fallback, [("amount", amount.as_str())]).to_string()
    }
}

fn available_at_label(locale: Locale, timestamp: u64, zone: Option<chrono_tz::Tz>) -> String {
    let date = DateTime::<Utc>::from_timestamp_millis(timestamp as i64)
        .map(|date| {
            zone.map(|zone| date.with_timezone(&zone))
                .map(|date| date.format("%d/%m").to_string())
                .unwrap_or_else(|| date.with_timezone(&Local).format("%d/%m").to_string())
        })
        .unwrap_or_default();
    tr_args(
        locale,
        "profile-hover.availableAt",
        "Disponível {date}",
        [("date", date.as_str())],
    )
    .to_string()
}

#[derive(Clone, Debug)]
pub enum ChatProfileHoverCardIntent {
    ConversationRequested {
        chat_title: String,
    },
    QuickMessageRequested {
        conversation_id: String,
        message: String,
    },
    EmailRequested {
        email: String,
    },
    CopyEmailRequested {
        email: String,
    },
    ProfileDetailsRequested {
        profile: HoverProfile,
        view: String,
    },
    DismissRequested,
}

type IntentHandler = Rc<dyn Fn(ChatProfileHoverCardIntent)>;

/// Interactive profile card shown while hovering a direct conversation avatar.
/// Quick messages and the organization preview are local demo state; navigation
/// actions are returned to the shell through the typed intent handler.
pub struct ChatProfileHoverCard {
    pub theme: Theme,
    pub locale: Locale,
    pub profile: HoverProfile,
    width: f32,
    height: f32,
    pub profile_loading: bool,
    pub profile_issue: String,
    details_revealed: bool,
    details_reveal_generation: u64,
    pub quick_message_draft: String,
    pub quick_message_status: String,
    pub organization_view: bool,
    pub more_details_visible: bool,
    on_intent: Option<IntentHandler>,
    quick_message_focus: Option<FocusHandle>,
}

impl ChatProfileHoverCard {
    pub fn new(theme: Theme, locale: Locale, profile: HoverProfile) -> Self {
        Self {
            theme,
            locale,
            profile,
            width: 340.,
            height: 447.,
            profile_loading: false,
            profile_issue: String::new(),
            details_revealed: false,
            details_reveal_generation: 0,
            quick_message_draft: String::new(),
            quick_message_status: String::new(),
            organization_view: false,
            more_details_visible: false,
            on_intent: None,
            quick_message_focus: None,
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        profile: HoverProfile,
        on_intent: impl Fn(ChatProfileHoverCardIntent) + 'static,
    ) -> Self {
        let mut card = Self::new(theme, locale, profile);
        card.on_intent = Some(Rc::new(on_intent));
        card
    }

    pub fn set_action_handler(&mut self, on_intent: impl Fn(ChatProfileHoverCardIntent) + 'static) {
        self.on_intent = Some(Rc::new(on_intent));
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale) {
        self.theme = theme;
        self.locale = locale;
    }

    pub fn set_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        if (self.width - width).abs() > f32::EPSILON || (self.height - height).abs() > f32::EPSILON
        {
            self.width = width;
            self.height = height;
            cx.notify();
        }
    }

    pub(super) fn set_details_revealed(
        &mut self,
        revealed: bool,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if self.details_revealed != revealed || self.details_reveal_generation != generation {
            self.details_revealed = revealed;
            self.details_reveal_generation = generation;
            cx.notify();
        }
    }

    pub fn set_profile(&mut self, profile: HoverProfile, cx: &mut Context<Self>) {
        self.profile = profile;
        cx.notify();
    }

    pub fn set_photo(&mut self, photo: Option<Arc<str>>, cx: &mut Context<Self>) {
        if self.profile.photo != photo {
            self.profile.photo = photo;
            cx.notify();
        }
    }

    pub fn notify_dismissed(&self) {
        self.emit(ChatProfileHoverCardIntent::DismissRequested);
    }

    fn emit(&self, intent: ChatProfileHoverCardIntent) {
        if let Some(handler) = &self.on_intent {
            handler(intent);
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.quick_message_draft.clear();
        self.quick_message_status.clear();
        self.organization_view = false;
        self.more_details_visible = false;
        self.emit(ChatProfileHoverCardIntent::DismissRequested);
        cx.notify();
    }

    fn request_conversation(&mut self, cx: &mut Context<Self>) {
        if self.profile.conversation_id.is_empty() {
            return;
        }
        let chat_title = if self.profile.chat_title.is_empty() {
            self.profile.display_name.clone()
        } else {
            self.profile.chat_title.clone()
        };
        if !chat_title.is_empty() {
            self.emit(ChatProfileHoverCardIntent::ConversationRequested { chat_title });
        }
        self.dismiss(cx);
    }

    fn request_profile_details(&mut self, view: &str, cx: &mut Context<Self>) {
        let profile = self.profile.clone();
        self.dismiss(cx);
        self.emit(ChatProfileHoverCardIntent::ProfileDetailsRequested {
            profile,
            view: view.to_owned(),
        });
    }

    fn send_quick_message(&mut self, cx: &mut Context<Self>) {
        let message = self.quick_message_draft.trim().to_owned();
        if message.is_empty() || self.profile.conversation_id.is_empty() {
            return;
        }
        self.quick_message_draft.clear();
        self.quick_message_status = tr(
            self.locale,
            "profile-hover.quickMessageSending",
            "Enviando mensagem…",
        )
        .to_string();
        self.emit(ChatProfileHoverCardIntent::QuickMessageRequested {
            conversation_id: self.profile.conversation_id.clone(),
            message,
        });
        self.dismiss(cx);
    }

    fn edit_quick_message(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "backspace" => {
                self.quick_message_draft.pop();
                self.quick_message_status.clear();
            }
            "enter" | "return" => {
                self.send_quick_message(cx);
                return;
            }
            _ if !event.keystroke.modifiers.control
                && !event.keystroke.modifiers.platform
                && let Some(character) = event.keystroke.key_char.as_ref() =>
            {
                self.quick_message_draft.push_str(character);
                self.quick_message_status.clear();
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Render for ChatProfileHoverCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.profile_hover_card");
        if self.quick_message_focus.is_none() {
            self.quick_message_focus = Some(cx.focus_handle());
        }
        let theme = self.theme;
        let locale = self.locale;
        let width = self.width;
        let height = self.height;
        let profile = self.profile.clone();
        let photo_source = profile.photo.as_deref().and_then(chat_photo_source);
        let details_revealed = self.details_revealed;
        let details_reveal_generation = self.details_reveal_generation;
        let reduce_motion = cx.reduce_motion();
        let quick_message_focus = self
            .quick_message_focus
            .clone()
            .expect("quick message focus initialized");
        let org_view = self.organization_view;
        let presence_label = presence_label(locale, &profile.presence);
        let out_of_office_text = if profile.out_of_office_message.is_empty() {
            tr(
                locale,
                "profile-hover.outOfOfficeActive",
                "Ausente do escritório",
            )
            .to_string()
        } else {
            profile.out_of_office_message.clone()
        };
        let work_location_text = match profile.work_location.as_str() {
            "Office" => tr(locale, "profile-hover.office", "No escritório").to_string(),
            "Remote" => tr(locale, "profile-hover.remote", "Remoto").to_string(),
            other => other.to_owned(),
        };

        let avatar = div()
            .relative()
            .size(px(72.))
            .rounded_full()
            .bg(rgb(if profile.tint == 0 {
                theme.avatar_palette_color(0)
            } else {
                profile.tint
            }))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(20.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(theme.color_rgb("textOnAccent")))
            .child(profile.initials.clone())
            .when_some(photo_source, |element, photo| {
                element.child(
                    img(photo)
                        .id("profile-hover-avatar-photo")
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when(!profile.presence.is_empty(), |element| {
                element.child(presence_badge(theme, &profile.presence))
            });

        let header = div()
            .flex()
            .flex_col()
            .h(px(151.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(100.))
                    .px(px(24.))
                    .pt(px(12.))
                    .gap(px(20.))
                    .child(avatar)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.color_rgb("chatRowUnread")))
                                    .child(profile.display_name.clone()),
                            )
                            .child(div().text_size(px(12.)).text_color(rgb(theme.muted)).child(
                                if !profile.department.is_empty() {
                                    profile.department.clone()
                                } else {
                                    profile.job_title.clone()
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(45.))
                    .px(px(24.))
                    .gap(px(6.))
                    .child(icon_button(
                        "profile-hover-chat",
                        "ChatRegular",
                        locale,
                        "profile-hover.chat",
                        "Conversar",
                        theme,
                        !profile.conversation_id.is_empty(),
                        cx.listener(|this, _, _, cx| this.request_conversation(cx)),
                    ))
                    .child(icon_button(
                        "profile-hover-org",
                        "OrganizationRegular",
                        locale,
                        "profile-hover.org",
                        "Ver perfil e organograma",
                        theme,
                        true,
                        cx.listener(|this, _, _, cx| {
                            this.organization_view = true;
                            cx.notify();
                        }),
                    ))
                    .child(icon_button(
                        "profile-hover-video-disabled",
                        "VideoRegular",
                        locale,
                        "profile-hover.videoUnavailable",
                        "Chamada de vídeo indisponível",
                        theme,
                        false,
                        cx.listener(|_, _, _, _| {}),
                    ))
                    .child(icon_button(
                        "profile-hover-audio-disabled",
                        "CallRegular",
                        locale,
                        "profile-hover.audioUnavailable",
                        "Chamada de áudio indisponível",
                        theme,
                        false,
                        cx.listener(|_, _, _, _| {}),
                    ))
                    .child(icon_button(
                        "profile-hover-email",
                        "MailRegular",
                        locale,
                        "profile-hover.email",
                        "Enviar e-mail",
                        theme,
                        !profile.email.is_empty(),
                        cx.listener({
                            let email = profile.email.clone();
                            move |this, _, _, cx| {
                                if !email.is_empty() {
                                    this.emit(ChatProfileHoverCardIntent::EmailRequested {
                                        email: email.clone(),
                                    });
                                    cx.notify();
                                }
                            }
                        }),
                    ))
                    .child(icon_button(
                        "profile-hover-copy-email",
                        "CopyRegular",
                        locale,
                        "profile-hover.copyEmail",
                        "Copiar e-mail",
                        theme,
                        !profile.email.is_empty(),
                        cx.listener(move |this, _, _, cx| {
                            if !this.profile.email.is_empty() {
                                this.emit(ChatProfileHoverCardIntent::CopyEmailRequested {
                                    email: this.profile.email.clone(),
                                });
                                cx.notify();
                            }
                        }),
                    ))
                    .child(linkedin_button(theme, locale)),
            );

        let quick_message_input = quick_message_input(
            theme,
            locale,
            &self.quick_message_draft,
            &quick_message_focus,
            cx.listener(Self::edit_quick_message),
        );
        let presence_detail = presence_detail(theme, locale, &profile, &presence_label);

        let organization_body = div()
            .id("profile-hover-organization")
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(text_button(
                "profile-hover-back",
                tr(locale, "profile-hover.backToProfile", "Voltar ao perfil"),
                theme,
                11.,
                gpui::FontWeight::NORMAL,
                cx.listener(|this, _, _, cx| {
                    this.organization_view = false;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.color_rgb("chatRowUnread")))
                    .child(tr(locale, "profile-hover.orgChart", "Organograma")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(54.))
                    .px(px(10.))
                    .gap(px(9.))
                    .rounded(px(4.))
                    .bg(rgb(theme.surface2))
                    .child(small_avatar(theme, &profile))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(profile.display_name.clone())
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(tr(locale, "profile-hover.thisPerson", "Esta pessoa")),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(tr(locale, "profile-hover.orgManager", "Gestor")),
            )
            .when(profile.manager_name.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "profile-hover.noManager",
                            "Gestor não informado",
                        )),
                )
            })
            .when(!profile.manager_name.is_empty(), |element| {
                element.child(org_person_card(
                    theme,
                    locale,
                    &profile.manager_name,
                    &profile.manager_title,
                    "profile-hover.managerLabel",
                    "Gestor",
                ))
            })
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(tr(
                        locale,
                        "profile-hover.directReports",
                        "Relatórios diretos",
                    )),
            )
            .when(profile.direct_reports.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(tr(
                            locale,
                            "profile-hover.noDirectReports",
                            "Nenhum relatório direto informado",
                        )),
                )
            })
            .children(profile.direct_reports.iter().map(|(name, title)| {
                org_person_card(
                    theme,
                    locale,
                    name,
                    title,
                    "profile-hover.reportLabel",
                    "Relatório direto",
                )
            }));

        let profile_details = div()
            .mx(px(6.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(text_button(
                "profile-hover-profile-details",
                format!("{}  ›", tr(locale, "profile-hover.profile", "Perfil")),
                theme,
                12.,
                gpui::FontWeight::SEMIBOLD,
                cx.listener(|this, _, _, cx| this.request_profile_details("profile", cx)),
            ))
            .when(!profile.email.is_empty(), |element| {
                element.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(fluent_icon("MailRegular", icon_tone(theme), 16.))
                        .child(profile.email.clone())
                        .text_size(px(11.))
                        .text_color(rgb(theme.brand_bright)),
                )
            })
            .when(
                !profile.department.is_empty()
                    && !profile.job_title.is_empty()
                    && profile.department != profile.job_title,
                |element| {
                    element.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(fluent_icon("BriefcaseRegular", icon_tone(theme), 16.))
                            .child(profile.job_title.clone())
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted)),
                    )
                },
            )
            .child(text_button(
                "profile-hover-show-more",
                tr(locale, "profile-hover.showMore", "Mostrar mais"),
                theme,
                12.,
                gpui::FontWeight::MEDIUM,
                cx.listener(|this, _, _, cx| this.request_profile_details("overview", cx)),
            ));

        let profile_body = div()
            .id("profile-hover-details")
            .flex()
            .flex_col()
            .w_full()
            .when(!profile.conversation_id.is_empty(), |element| {
                element.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(quick_message_input)
                        .child(icon_button(
                            "profile-hover-send-quick-message",
                            "SendRegular",
                            locale,
                            "profile-hover.sendQuickMessage",
                            "Enviar mensagem",
                            theme,
                            !self.quick_message_draft.trim().is_empty(),
                            cx.listener(|this, _, _, cx| this.send_quick_message(cx)),
                        )),
                )
            })
            .when(!self.quick_message_status.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.success))
                        .child(self.quick_message_status.clone()),
                )
            })
            .when(!self.profile_issue.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.danger))
                        .child(self.profile_issue.clone()),
                )
            })
            .child(div().h(px(12.)))
            .child(presence_detail)
            .when(!profile.status_message.is_empty(), |element| {
                element.child(status_text_row(
                    theme,
                    locale,
                    "ChatRegular",
                    tr(locale, "profile-hover.statusMessage", "Mensagem de status"),
                    &profile.status_message,
                ))
            })
            .when(profile.out_of_office, |element| {
                element.child(status_text_row(
                    theme,
                    locale,
                    "CalendarLtrRegular",
                    tr(locale, "profile-hover.outOfOffice", "Fora do escritório"),
                    &out_of_office_text,
                ))
            })
            .when(!profile.work_location.is_empty(), |element| {
                element.child(status_text_row(
                    theme,
                    locale,
                    "BuildingRegular",
                    tr(locale, "profile-hover.workLocation", "Local de trabalho"),
                    &work_location_text,
                ))
            })
            .child(div().h(px(12.)))
            .child(profile_details)
            .child(div().h(px(12.)))
            .child(div().h(px(1.)).bg(rgb(theme.line)))
            .child(div().h(px(12.)))
            .child(
                div()
                    .mx(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(linkedin_badge(theme))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.color_rgb("chatRowUnread")))
                            .child(tr(locale, "profile-hover.linkedinTitle", "LinkedIn")),
                    ),
            )
            .child(
                div()
                    .mx(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(tr(locale, "profile-hover.notProvided", "Não informado")),
            )
            .when(self.profile_loading, |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(tr(locale, "profile-hover.loadingContact", "Carregando…")),
                )
            });

        let content = div()
            .id("profile-hover-body")
            .flex()
            .flex_col()
            .w_full()
            .px(px(14.))
            .child(div().h(px(14.)))
            .when(org_view, |element| element.child(organization_body))
            .when(!org_view, |element| element.child(profile_body));

        let scroll = div()
            .id("profile-hover-scroll")
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(content);
        let scroll = if details_revealed && !reduce_motion {
            scroll
                .with_animation(
                    ("profile-hover-scroll-reveal", details_reveal_generation),
                    Animation::new(Duration::from_millis(210)).with_easing(ease_out_quint()),
                    |element, progress| element.opacity(progress).top(px(7. * (1. - progress))),
                )
                .into_any_element()
        } else {
            scroll.into_any_element()
        };

        let card = div()
            .id("chat-profile-hover-card")
            .flex()
            .flex_col()
            .w(px(width))
            .h(px(if details_revealed {
                height
            } else {
                PROFILE_HOVER_HEADER_HEIGHT.min(height)
            }))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.color_rgb("profileDialogBorder")))
            .bg(rgb(theme.color_rgb("profileDialogBackground")))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(header)
            .child(scroll)
            .when(!self.profile_loading, |element| element);
        if details_revealed && !reduce_motion {
            card.with_animation(
                ("profile-hover-card-height", details_reveal_generation),
                Animation::new(Duration::from_millis(210)).with_easing(ease_out_quint()),
                move |element, progress| {
                    element.h(px(PROFILE_HOVER_HEADER_HEIGHT
                        + (height - PROFILE_HOVER_HEADER_HEIGHT) * progress))
                },
            )
            .into_any_element()
        } else {
            card.into_any_element()
        }
    }
}

fn icon_tone(theme: Theme) -> &'static str {
    if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    }
}

fn presence_label(locale: Locale, presence: &str) -> SharedString {
    let (key, fallback) = match presence {
        "available" | "online" => ("online", "Disponível"),
        "busy" => ("busy", "Ocupado"),
        "dnd" => ("dnd", "Não incomodar"),
        "away" => ("away", "Ausente"),
        "offline" => ("offline", "Aparecer offline"),
        _ => {
            return tr(
                locale,
                "profile-hover.presenceUnavailable",
                "Presença indisponível",
            );
        }
    };
    tr(locale, &format!("presence.status.{key}"), fallback)
}

fn presence_badge(theme: Theme, presence: &str) -> impl IntoElement {
    let ring_color = theme.color_rgb("profileDialogBackground");
    div()
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(24.))
        .rounded_full()
        .bg(rgb(ring_color))
        .flex()
        .items_center()
        .justify_center()
        .child(super::presence_badge::badge(
            theme,
            presence,
            super::presence_badge::PresenceBadgeVariant::ChatProfileAvatar,
            ring_color,
        ))
}

fn small_avatar(theme: Theme, profile: &HoverProfile) -> impl IntoElement {
    div()
        .size(px(34.))
        .rounded_full()
        .bg(rgb(if profile.tint == 0 {
            theme.avatar_palette_color(0)
        } else {
            profile.tint
        }))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(theme.color_rgb("textOnAccent")))
        .child(profile.initials.clone())
}

fn org_person_card(
    theme: Theme,
    locale: Locale,
    name: &str,
    title: &str,
    label_key: &str,
    fallback_label: &str,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .min_h(px(48.))
        .px(px(10.))
        .gap(px(9.))
        .rounded(px(4.))
        .bg(rgb(theme.surface2))
        .child(
            div()
                .size(px(30.))
                .rounded_full()
                .bg(rgb(theme.brand))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme.color_rgb("textOnAccent")))
                .child(profile_initials(name)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.text))
                        .child(name.to_owned()),
                )
                .child(div().text_size(px(10.)).text_color(rgb(theme.muted)).child(
                    if title.is_empty() {
                        tr(locale, label_key, fallback_label)
                    } else {
                        title.to_owned().into()
                    },
                )),
        )
}

fn profile_initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

fn status_text_row(
    theme: Theme,
    _locale: Locale,
    icon: &'static str,
    label: SharedString,
    value: &str,
) -> impl IntoElement {
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .px(px(10.))
        .py(px(7.))
        .child(fluent_icon(icon, icon_tone(theme), 16.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.text))
                        .child(value.to_owned()),
                ),
        )
}

fn presence_detail(
    theme: Theme,
    locale: Locale,
    profile: &HoverProfile,
    presence_label: &str,
) -> impl IntoElement {
    let presence_text = if !profile.presence_text.is_empty() {
        profile.presence_text.clone()
    } else {
        presence_label.to_owned()
    };
    let local_time = if !profile.local_time_label.is_empty() {
        profile.local_time_label.clone()
    } else if !profile.local_time.is_empty() {
        tr(
            locale,
            "profile-hover.localTime",
            "{time} · Seu horário local",
        )
        .replace("{time}", &profile.local_time)
    } else {
        String::new()
    };
    let availability_summary = match (
        profile.last_seen_text.is_empty(),
        profile.busy_until_text.is_empty(),
    ) {
        (false, false) => format!("{} • {}", profile.last_seen_text, profile.busy_until_text),
        (false, true) => profile.last_seen_text.clone(),
        (true, false) => profile.busy_until_text.clone(),
        (true, true) => String::new(),
    };
    div()
        .flex()
        .flex_col()
        .border_1()
        .border_color(rgb(theme.color_rgb("chatRowHoverBorder")))
        .rounded(px(2.))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .px(px(10.))
                .py(px(8.))
                .child(super::presence_badge::badge(
                    theme,
                    &profile.presence,
                    super::presence_badge::PresenceBadgeVariant::ChatProfileStatus,
                    theme.color_rgb("surface1"),
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.color_rgb("chatRowUnread")))
                                .child(presence_text),
                        )
                        .when(!availability_summary.is_empty(), |element| {
                            element.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(availability_summary.clone()),
                            )
                        })
                        .when(!profile.working_hours_text.is_empty(), |element| {
                            element.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(profile.working_hours_text.clone()),
                            )
                        })
                        .when(
                            profile.busy_until_text.is_empty()
                                && profile.last_seen_text.is_empty()
                                && profile.working_hours_text.is_empty()
                                && !profile.presence.is_empty()
                                && profile.presence != "offline",
                            |element| {
                                element.child(
                                    div().text_size(px(12.)).text_color(rgb(theme.muted)).child(
                                        tr(
                                            locale,
                                            "profile-hover.currentPresence",
                                            "Presença atual do Teams",
                                        ),
                                    ),
                                )
                            },
                        ),
                ),
        )
        .when(!local_time.is_empty(), |element| {
            element.child(div().h(px(1.)).bg(rgb(theme.line))).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(9.))
                    .child(fluent_icon("ClockRegular", icon_tone(theme), 16.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme.text))
                            .child(local_time),
                    ),
            )
        })
}

fn quick_message_input(
    theme: Theme,
    locale: Locale,
    value: &str,
    focus: &FocusHandle,
    on_key_down: impl Fn(&KeyDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let focus_on_click = focus.clone();
    div()
        .id("profile-hover-quick-message-input")
        .track_focus(focus)
        .flex_1()
        .h(px(32.))
        .px(px(8.))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.color_rgb("profileQuickMessageBackground")))
        .text_size(px(12.))
        .text_color(rgb(if value.is_empty() {
            theme.muted
        } else {
            theme.text
        }))
        .child(if value.is_empty() {
            tr(
                locale,
                "profile-hover.quickMessage",
                "Enviar uma mensagem rápida",
            )
        } else {
            value.to_owned().into()
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&focus_on_click, cx);
        })
        .on_key_down(on_key_down)
}

fn icon_button(
    id: &'static str,
    icon: &'static str,
    locale: Locale,
    label_key: &'static str,
    fallback: &'static str,
    theme: Theme,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(32.))
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .opacity(if enabled { 1. } else { 0.55 })
        .when(enabled, |element| element.cursor_pointer())
        .when(enabled, |element| {
            element.hover(|style| style.bg(rgb(theme.color_rgb("brandWash"))))
        })
        .child(fluent_icon(icon, icon_tone(theme), 17.))
        .tooltip(move |_, cx| {
            cx.new(|_| {
                crate::ui::shared::StyledToolTip::new(theme, tr(locale, label_key, fallback))
            })
            .into()
        })
        .on_click(on_click)
}

fn linkedin_button(theme: Theme, locale: Locale) -> impl IntoElement {
    div()
        .id("profile-hover-linkedin-disabled")
        .size(px(32.))
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.55)
        .child(linkedin_badge(theme))
        .tooltip(move |_, cx| {
            cx.new(|_| {
                crate::ui::shared::StyledToolTip::new(
                    theme,
                    tr(locale, "profile-hover.linkedin", "LinkedIn indisponível"),
                )
            })
            .into()
        })
}

fn linkedin_badge(theme: Theme) -> impl IntoElement {
    div()
        .size(px(16.))
        .rounded(px(2.))
        .bg(rgb(theme.color_rgb("linkedinBrand")))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(theme.color_rgb("textOnAccent")))
        .child("in")
}

fn text_button(
    id: &'static str,
    label: impl Into<SharedString>,
    theme: Theme,
    font_size: f32,
    font_weight: gpui::FontWeight,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(id)
        .py(px(3.))
        .text_size(px(font_size))
        .font_weight(font_weight)
        .text_color(rgb(theme.brand_bright))
        .cursor_pointer()
        .child(label)
        .on_click(on_click)
}

/// Resolve the same in-memory photo for the hover card and the timeline.
pub(super) fn chat_photo_source(photo: &str) -> Option<ImageSource> {
    let photo = photo.trim();
    if photo.is_empty() {
        return None;
    }
    if photo.starts_with("data:") {
        return super::chat_list_item::avatar_image_source(photo);
    }
    let resolved = super::resolve_chat_asset_path(photo);
    if let Ok(url) = url::Url::parse(&resolved)
        && url.scheme() == "file"
    {
        return url.to_file_path().ok().map(ImageSource::from);
    }
    if PathBuf::from(&resolved).is_absolute() {
        return Some(ImageSource::from(PathBuf::from(resolved)));
    }
    Some(ImageSource::from(resolved))
}
