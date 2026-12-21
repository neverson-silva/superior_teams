use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate, NaiveTime};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, ListAlignment, ListOffset, ListState,
    Pixels, Point, SharedString, Window, div, prelude::*, px, rgb,
};

use super::{
    ChatAction, ChatMessage, ChatView, message_content_view, message_delivery_status,
    normalize_message_sender, translation_state_key,
};
use crate::domain::{message::reaction_unicode, message_content::MessageContent};
use crate::ui::{
    assets::fluent_icon,
    i18n::{tr, tr_args},
    theme::{ThemeVariant, chat_layout},
};

/// Virtual row measurements for the current paged message window. Only these
/// compact stamps are retained alongside the existing message projections.
pub(super) struct MessageTimeline {
    pub(super) list: ListState,
    rows: Vec<RowStamp>,
    read_at: Option<DateTime<FixedOffset>>,
    last_read_index: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RowStamp {
    id: u64,
    layout: u64,
    content_layout: u64,
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn parse_reaction_groups(value: &str) -> Vec<(String, u32)> {
    let parts = value.split_whitespace().collect::<Vec<_>>();
    let mut groups = Vec::new();
    let mut index = 0;

    while index < parts.len() {
        let reaction = parts[index];
        let count = parts
            .get(index + 1)
            .and_then(|value| value.parse::<u32>().ok());
        groups.push((reaction.to_owned(), count.unwrap_or(1)));
        index += if count.is_some() { 2 } else { 1 };
    }

    groups
}

impl RowStamp {
    fn for_message(message: &ChatMessage) -> Self {
        let id = if message.id.is_empty() {
            hash((
                &message.author,
                &message.time,
                &message.body,
                &message.content_json,
            ))
        } else {
            hash(&message.id)
        };
        // Keep the expensive content identity separate from row geometry.
        // The renderer uses this key for a virtual-row scoped parsed-content
        // and intrinsic-width cache.
        let content_layout = hash((
            &message.body,
            &message.content_json,
            message.has_application_sender(),
        ));
        #[cfg(target_os = "linux")]
        let layout = {
            // `sync` may stamp many messages after a page update. Hash the
            // reaction projection in place so each message does not allocate
            // a temporary Vec just to compare its layout.
            let mut hasher = DefaultHasher::new();
            message.created_at.hash(&mut hasher);
            message.date.hash(&mut hasher);
            message.time.hash(&mut hasher);
            message.sender_id.hash(&mut hasher);
            message.author.hash(&mut hasher);
            content_layout.hash(&mut hasher);
            message.mine.hash(&mut hasher);
            message.has_attachment.hash(&mut hasher);
            message.reaction.hash(&mut hasher);
            message.reactions.len().hash(&mut hasher);
            for reaction in &message.reactions {
                reaction.reaction_type.as_str().hash(&mut hasher);
                reaction.count.hash(&mut hasher);
                reaction.is_mine.hash(&mut hasher);
            }
            message.delivery_state.hash(&mut hasher);
            message.read_receipt_state.hash(&mut hasher);
            hasher.finish()
        };

        #[cfg(not(target_os = "linux"))]
        let layout = {
            let reaction_layout = message
                .reactions
                .iter()
                .map(|reaction| {
                    (
                        reaction.reaction_type.as_str(),
                        reaction.count,
                        reaction.is_mine,
                    )
                })
                .collect::<Vec<_>>();
            hash((
                &message.created_at,
                &message.date,
                &message.time,
                &message.sender_id,
                &message.author,
                content_layout,
                message.mine,
                message.has_attachment,
                (&message.reaction, reaction_layout),
                &message.delivery_state,
                &message.read_receipt_state,
            ))
        };
        Self {
            id,
            layout,
            content_layout,
        }
    }
}

/// The first real incoming message after the known read horizon. A horizon
/// before the loaded page still has a valid boundary at the top of that page.
fn last_read_index(
    messages: &[ChatMessage],
    marker: Option<DateTime<FixedOffset>>,
) -> Option<usize> {
    let marker = marker?;
    messages.iter().position(|message| {
        !message.mine
            && !matches!(message.delivery_state.as_str(), "system" | "deleted")
            && meeting_event(message).is_none()
            && DateTime::parse_from_rfc3339(&message.created_at)
                .is_ok_and(|created| created > marker)
    })
}

impl MessageTimeline {
    pub(super) fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            rows: Vec::new(),
            read_at: None,
            last_read_index: None,
        }
    }

    pub(super) fn set_read_marker(&mut self, marker: Option<&str>, messages: &[ChatMessage]) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.chat.message_timeline.set_read_marker");
        self.read_at = marker.and_then(|value| DateTime::parse_from_rfc3339(value).ok());
        self.sync(messages);
    }

    pub(super) fn sync(&mut self, messages: &[ChatMessage]) {
        // Compute once per message-window update, including older/newer pages.
        // No row performs a scan of the history during rendering.
        self.last_read_index = last_read_index(messages, self.read_at);
        let new_rows = messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                let mut stamp = RowStamp::for_message(message);
                let day_boundary = message_day(message).is_some()
                    && index
                        .checked_sub(1)
                        .and_then(|index| messages.get(index))
                        .and_then(message_day)
                        != message_day(message);
                stamp.layout = hash((
                    stamp.layout,
                    self.last_read_index == Some(index),
                    day_boundary,
                ));
                stamp
            })
            .collect::<Vec<_>>();
        if self.rows == new_rows {
            return;
        }

        let indices = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.id, index))
            .collect::<HashMap<_, _>>();
        let mut old_cursor = 0;
        let mut new_cursor = 0;
        for (index, row) in new_rows.iter().enumerate() {
            let Some(old_index) = indices.get(&row.id).copied().filter(|&i| i >= old_cursor) else {
                continue;
            };
            if old_index != old_cursor || index != new_cursor {
                self.list.splice(
                    new_cursor..new_cursor + old_index - old_cursor,
                    index - new_cursor,
                );
            }
            // A message boundary is affected when either adjacent delegate
            // changes because group headers, corners and gaps are derived there.
            let neighbors_changed = self.rows.get(old_index.wrapping_sub(1))
                != new_rows.get(index.wrapping_sub(1))
                || self.rows.get(old_index + 1) != new_rows.get(index + 1);
            if self.rows[old_index] != *row || neighbors_changed {
                self.list.remeasure_items(index..index + 1);
            }
            old_cursor = old_index + 1;
            new_cursor = index + 1;
        }
        if old_cursor != self.rows.len() || new_cursor != new_rows.len() {
            self.list.splice(
                new_cursor..new_cursor + self.rows.len() - old_cursor,
                new_rows.len() - new_cursor,
            );
        }
        self.rows = new_rows;
    }

    pub(super) fn content_layout_key(&self, index: usize) -> Option<u64> {
        self.rows.get(index).map(|row| row.content_layout)
    }

    pub(super) fn logical_scroll_top(&self) -> (usize, Pixels) {
        let top = self.list.logical_scroll_top();
        (top.item_ix, top.offset_in_item)
    }

    pub(super) fn offset(&self) -> Point<Pixels> {
        self.list.scroll_px_offset_for_scrollbar()
    }

    pub(super) fn max_offset(&self) -> Point<Pixels> {
        self.list.max_offset_for_scrollbar()
    }

    pub(super) fn scroll_to_bottom(&self) {
        self.list.scroll_to_end();
    }

    pub(super) fn scroll_to_item(&self, index: usize) {
        self.scroll_to_item_offset(index, px(0.));
    }

    pub(super) fn scroll_to_item_offset(&self, index: usize, offset: Pixels) {
        self.list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: offset,
        });
    }
}

pub(super) fn meeting_event(message: &ChatMessage) -> Option<serde_json::Value> {
    if !message.content_json.contains("\"meetingEvent\"") {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(&message.content_json)
        .ok()?
        .as_object_mut()?
        .remove("meetingEvent")
        .filter(|event| !event.is_null() && event.as_bool() != Some(false))
}

fn event_field<'a>(event: &'a serde_json::Value, fields: &[&str]) -> Option<&'a str> {
    fields.iter().find_map(|field| {
        event
            .get("detail")
            .and_then(|detail| detail.get(*field))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    })
}

fn event_actor<'a>(
    event: &'a serde_json::Value,
    message: &'a ChatMessage,
    locale: crate::ui::i18n::Locale,
) -> String {
    event
        .pointer("/detail/initiator/user/displayName")
        .or_else(|| event.pointer("/detail/initiator/application/displayName"))
        .or_else(|| event.pointer("/detail/member/displayName"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .or_else(|| {
            (!message.author.trim().is_empty()
                && !message.author.eq_ignore_ascii_case("Microsoft Teams"))
            .then_some(message.author.trim())
        })
        .map(str::to_owned)
        .unwrap_or_else(|| tr(locale, "chat-screen.unknownPerson", "Alguém").to_string())
}

fn event_members(event: &serde_json::Value, locale: crate::ui::i18n::Locale) -> String {
    let names = event
        .get("detail")
        .and_then(|detail| detail.get("members"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|member| {
            member
                .get("displayName")
                .and_then(serde_json::Value::as_str)
        })
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    if names.is_empty() {
        event
            .pointer("/detail/member/displayName")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| tr(locale, "chat-event.someMembers", "participantes").to_string())
    } else {
        names.join(", ")
    }
}

fn event_name(event: &serde_json::Value, locale: crate::ui::i18n::Locale) -> String {
    event_field(
        event,
        &[
            "newName",
            "newTopic",
            "topic",
            "chatDisplayName",
            "channelDisplayName",
            "teamDisplayName",
            "tabDisplayName",
            "appDisplayName",
            "displayName",
            "name",
            "title",
        ],
    )
    .map(str::to_owned)
    .unwrap_or_else(|| tr(locale, "chat-event.unnamedItem", "um item").to_string())
}

fn event_summary(
    event: &serde_json::Value,
    message: &ChatMessage,
    locale: crate::ui::i18n::Locale,
) -> (String, &'static str) {
    let detail_type = event
        .pointer("/detail/@odata.type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .rsplit('.')
        .next()
        .unwrap_or_default();
    let actor = event_actor(event, message, locale);
    let members = event_members(event, locale);
    let name = event_name(event, locale);
    let call_event_type = event_field(event, &["callEventType"]).unwrap_or("meeting");
    let (key, fallback, icon) = match detail_type {
        "callStartedEventMessageDetail" if call_event_type.eq_ignore_ascii_case("call") => (
            "chat-event.callStartedCall",
            "{initiator} iniciou uma chamada.",
            "CallRegular",
        ),
        "callStartedEventMessageDetail" if call_event_type.eq_ignore_ascii_case("screenShare") => (
            "chat-event.callStartedScreenShare",
            "{initiator} começou a compartilhar a tela.",
            "ShareScreenStartRegular",
        ),
        "callStartedEventMessageDetail"
            if call_event_type.eq_ignore_ascii_case("unknownFutureValue") =>
        {
            (
                "chat-event.callStartedUnknown",
                "{initiator} iniciou uma chamada ou reunião.",
                "VideoRegular",
            )
        }
        "callStartedEventMessageDetail" => (
            "chat-event.callStarted",
            "{initiator} iniciou uma reunião.",
            "VideoRegular",
        ),
        "callEndedEventMessageDetail" => (
            "chat-event.callEnded",
            "{initiator} encerrou a reunião.",
            "CallEndRegular",
        ),
        "callRecordingEventMessageDetail" => (
            "chat-event.callRecording",
            "{initiator} iniciou uma gravação.",
            "DocumentRegular",
        ),
        "callTranscriptEventMessageDetail" => (
            "chat-event.callTranscript",
            "{initiator} disponibilizou a transcrição.",
            "DocumentTextRegular",
        ),
        "membersAddedEventMessageDetail" => (
            "chat-event.membersAdded",
            "{initiator} adicionou {members}.",
            "PersonAddRegular",
        ),
        "membersDeletedEventMessageDetail" => (
            "chat-event.membersDeleted",
            "{initiator} removeu {members}.",
            "PersonSubtractRegular",
        ),
        "membersJoinedEventMessageDetail" => (
            "chat-event.membersJoined",
            "{members} entrou na reunião.",
            "PersonAddRegular",
        ),
        "membersLeftEventMessageDetail" => (
            "chat-event.membersLeft",
            "{members} saiu da reunião.",
            "PersonSubtractRegular",
        ),
        "chatRenamedEventMessageDetail" => (
            "chat-event.chatRenamed",
            "{initiator} alterou o nome do chat para {name}.",
            "EditRegular",
        ),
        "conversationMemberRoleUpdatedEventMessageDetail" => (
            "chat-event.memberRoleUpdated",
            "{initiator} atualizou a função de {members}.",
            "PeopleTeam24Regular",
        ),
        "meetingPolicyUpdatedEventMessageDetail" => (
            "chat-event.meetingPolicyUpdated",
            "{initiator} atualizou as configurações da reunião.",
            "Settings24Regular",
        ),
        "channelAddedEventMessageDetail" => (
            "chat-event.channelAdded",
            "{initiator} adicionou o canal {name}.",
            "ChatRegular",
        ),
        "channelDeletedEventMessageDetail" => (
            "chat-event.channelDeleted",
            "{initiator} excluiu o canal {name}.",
            "ChatRegular",
        ),
        "channelDescriptionUpdatedEventMessageDetail" => (
            "chat-event.channelDescriptionUpdated",
            "{initiator} atualizou a descrição do canal {name}.",
            "EditRegular",
        ),
        "channelRenamedEventMessageDetail" => (
            "chat-event.channelRenamed",
            "{initiator} renomeou o canal para {name}.",
            "EditRegular",
        ),
        "channelSharingUpdatedEventMessageDetail" => (
            "chat-event.channelSharingUpdated",
            "{initiator} compartilhou um canal.",
            "PeopleTeam24Regular",
        ),
        "channelSetAsFavoriteByDefaultEventMessageDetail" => (
            "chat-event.channelSetFavoriteDefault",
            "{initiator} definiu {name} como favorito padrão.",
            "PinRegular",
        ),
        "channelUnsetAsFavoriteByDefaultEventMessageDetail" => (
            "chat-event.channelUnsetFavoriteDefault",
            "{initiator} removeu {name} dos favoritos padrão.",
            "PinRegular",
        ),
        "messagePinnedEventMessageDetail" => (
            "chat-event.messagePinned",
            "{initiator} fixou uma mensagem.",
            "PinRegular",
        ),
        "messageUnpinnedEventMessageDetail" => (
            "chat-event.messageUnpinned",
            "{initiator} desafixou uma mensagem.",
            "PinRegular",
        ),
        "tabUpdatedEventMessageDetail" => (
            "chat-event.tabUpdated",
            "{initiator} atualizou a guia {name}.",
            "Apps24Regular",
        ),
        "teamArchivedEventMessageDetail" => (
            "chat-event.teamArchived",
            "{initiator} arquivou a equipe {name}.",
            "ArchiveRegular",
        ),
        "teamCreatedEventMessageDetail" => (
            "chat-event.teamCreated",
            "{initiator} criou a equipe {name}.",
            "PeopleTeam24Regular",
        ),
        "teamDescriptionUpdatedEventMessageDetail" => (
            "chat-event.teamDescriptionUpdated",
            "{initiator} atualizou a descrição da equipe {name}.",
            "EditRegular",
        ),
        "teamJoiningDisabledEventMessageDetail" => (
            "chat-event.teamJoiningDisabled",
            "{initiator} desativou a entrada na equipe {name}.",
            "PeopleTeam24Regular",
        ),
        "teamJoiningEnabledEventMessageDetail" => (
            "chat-event.teamJoiningEnabled",
            "{initiator} ativou a entrada na equipe {name}.",
            "PeopleTeam24Regular",
        ),
        "teamRenamedEventMessageDetail" => (
            "chat-event.teamRenamed",
            "{initiator} renomeou a equipe para {name}.",
            "EditRegular",
        ),
        "teamUnarchivedEventMessageDetail" => (
            "chat-event.teamUnarchived",
            "{initiator} desarquivou a equipe {name}.",
            "ArchiveRegular",
        ),
        "teamsAppInstalledEventMessageDetail" => (
            "chat-event.teamsAppInstalled",
            "{initiator} instalou o aplicativo {name}.",
            "Apps24Regular",
        ),
        "teamsAppRemovedEventMessageDetail" => (
            "chat-event.teamsAppRemoved",
            "{initiator} removeu o aplicativo {name}.",
            "Apps24Regular",
        ),
        "teamsAppUpgradedEventMessageDetail" => (
            "chat-event.teamsAppUpgraded",
            "{initiator} atualizou o aplicativo {name}.",
            "Apps24Regular",
        ),
        _ => ("chat-event.generic", "Atividade do chat.", "PeopleRegular"),
    };
    (
        tr_args(
            locale,
            key,
            fallback,
            [
                ("initiator", actor.as_str()),
                ("members", members.as_str()),
                ("name", name.as_str()),
            ],
        )
        .to_string(),
        icon,
    )
}

fn is_system(message: &ChatMessage) -> bool {
    message.delivery_state == "system" || meeting_event(message).is_some()
}

fn normalized_sender(id: &str) -> String {
    let lower = id.to_lowercase();
    lower
        .strip_prefix("8:orgid:")
        .unwrap_or(&lower)
        .trim()
        .to_owned()
}

pub(super) fn continues(previous: &ChatMessage, current: &ChatMessage) -> bool {
    if previous.mine != current.mine
        || previous.delivery_state == "deleted"
        || current.delivery_state == "deleted"
        || is_system(previous)
        || is_system(current)
    {
        return false;
    }
    let same_window = match (
        DateTime::parse_from_rfc3339(&previous.created_at),
        DateTime::parse_from_rfc3339(&current.created_at),
    ) {
        (Ok(previous_date), Ok(current_date)) => {
            let elapsed = current_date.signed_duration_since(previous_date);
            elapsed >= chrono::TimeDelta::zero()
                && elapsed <= chrono::TimeDelta::minutes(5)
                && previous_date.with_timezone(&Local).date_naive()
                    == current_date.with_timezone(&Local).date_naive()
        }
        _ => {
            !previous.date.is_empty()
                && previous.date == current.date
                && minute_of_day(&previous.time)
                    .zip(minute_of_day(&current.time))
                    .is_some_and(|(before, after)| (0..=5).contains(&(after - before)))
        }
    };
    if !same_window {
        return false;
    }
    if current.mine {
        return true;
    }
    let previous_id = normalized_sender(&previous.sender_id);
    let current_id = normalized_sender(&current.sender_id);
    if !previous_id.is_empty() && !current_id.is_empty() {
        return previous_id == current_id;
    }
    let author = previous.author.trim().to_lowercase();
    !author.is_empty() && author == current.author.trim().to_lowercase()
}

fn minute_of_day(time: &str) -> Option<i32> {
    let mut parts = time.split(':');
    let hour: i32 = parts.next()?.trim().parse().ok()?;
    let minute: i32 = parts.next()?.trim().parse().ok()?;
    Some(hour * 60 + minute)
}

/// Resolves fit-content sizing from the unwrapped, style-aware intrinsic
/// width, then clamps it to the actual space available in the conversation.
/// The text renderer remains responsible for soft wrapping at this final width;
/// min-content therefore affects line breaks after the clamp, not the bubble's
/// natural width. Explicit newlines are preserved by the measured text runs.
pub(super) fn fit_content_bubble_width(
    max_content_width: f32,
    horizontal_padding: f32,
    minimum_width: f32,
    available_width: f32,
) -> f32 {
    (max_content_width + horizontal_padding)
        .max(minimum_width)
        .min(available_width)
}

pub(super) fn row_gap(
    message: &ChatMessage,
    next: Option<&ChatMessage>,
    continues_next: bool,
) -> f32 {
    let Some(next) = next else {
        return 0.;
    };
    if is_system(message) && is_system(next) {
        8.
    } else if continues_next {
        if !message.reactions.is_empty()
            || message
                .reaction
                .as_deref()
                .is_some_and(|reaction| !reaction.trim().is_empty())
        {
            10.
        } else {
            2.
        }
    } else {
        12.
    }
}

pub(super) fn show_outgoing_time(previous: Option<&ChatMessage>, message: &ChatMessage) -> bool {
    message.mine
        && previous
            .is_none_or(|row| !row.mine || row.date != message.date || row.time != message.time)
}

fn resolve_quote_message_metadata(
    content_json: String,
    messages: &[ChatMessage],
    locale: crate::ui::i18n::Locale,
) -> (String, u64) {
    if !content_json.contains("\"kind\":\"quote\"") && !content_json.contains("\"kind\": \"quote\"")
    {
        return (content_json, 0);
    }
    let Ok(mut content) = serde_json::from_str::<serde_json::Value>(&content_json) else {
        return (content_json, 0);
    };
    if !resolve_quote_blocks(&mut content, messages, locale) {
        return (content_json, 0);
    }
    let Ok(resolved) = serde_json::to_string(&content) else {
        return (content_json, 0);
    };
    let revision = hash(&resolved);
    (resolved, revision)
}

fn resolve_quote_blocks(
    value: &mut serde_json::Value,
    messages: &[ChatMessage],
    locale: crate::ui::i18n::Locale,
) -> bool {
    match value {
        serde_json::Value::Array(values) => {
            let mut changed = false;
            for child in values {
                changed |= resolve_quote_blocks(child, messages, locale);
            }
            changed
        }
        serde_json::Value::Object(object) => {
            let mut changed = false;
            if object.get("kind").and_then(serde_json::Value::as_str) == Some("quote")
                && let Some(message_id) = object
                    .get("messageId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                && let Some(quoted) = messages.iter().find(|message| message.id == message_id)
            {
                if !quoted.author.trim().is_empty()
                    && object.get("senderName").and_then(serde_json::Value::as_str)
                        != Some(quoted.author.as_str())
                {
                    object.insert(
                        "senderName".into(),
                        serde_json::Value::String(quoted.author.clone()),
                    );
                    changed = true;
                }
                if let Some(time) = quote_time_for_message(quoted, locale)
                    && object.get("time").and_then(serde_json::Value::as_str) != Some(time.as_str())
                {
                    object.insert("time".into(), serde_json::Value::String(time));
                    changed = true;
                }
            }
            for child in object.values_mut() {
                changed |= resolve_quote_blocks(child, messages, locale);
            }
            changed
        }
        _ => false,
    }
}

fn quote_time_for_message(
    message: &ChatMessage,
    locale: crate::ui::i18n::Locale,
) -> Option<String> {
    if let Ok(timestamp) = DateTime::parse_from_rfc3339(&message.created_at) {
        let local = timestamp.with_timezone(&Local);
        return Some(format_quote_datetime(
            local.date_naive(),
            local.time(),
            locale,
        ));
    }
    let date = NaiveDate::parse_from_str(&message.date, "%Y-%m-%d").ok()?;
    let time = NaiveTime::parse_from_str(&message.time, "%H:%M").ok()?;
    Some(format_quote_datetime(date, time, locale))
}

pub(super) fn format_quote_time(value: &str, locale: crate::ui::i18n::Locale) -> String {
    let Some(timestamp) = DateTime::parse_from_rfc3339(value.trim()).ok() else {
        return value.to_owned();
    };
    let local = timestamp.with_timezone(&Local);
    format_quote_datetime(local.date_naive(), local.time(), locale)
}

fn format_quote_datetime(
    date: NaiveDate,
    time: NaiveTime,
    locale: crate::ui::i18n::Locale,
) -> String {
    if locale.resolved() == crate::ui::i18n::Locale::EnUs {
        format!("{} {}", date.format("%m/%d/%Y"), time.format("%I:%M %p"))
    } else {
        format!("{} {}", date.format("%d/%m/%Y"), time.format("%H:%M"))
    }
}

fn message_day(message: &ChatMessage) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(&message.created_at)
        .ok()
        .map(|date| date.with_timezone(&Local).date_naive())
        .or_else(|| NaiveDate::parse_from_str(&message.date, "%Y-%m-%d").ok())
}

fn day_label(date: NaiveDate, locale: crate::ui::i18n::Locale) -> String {
    let days = Local::now()
        .date_naive()
        .signed_duration_since(date)
        .num_days();
    match days {
        0 => tr(locale, "calendar-screen.today", "Hoje").to_string(),
        1 => tr(locale, "chat-screen.yesterday", "Ontem").to_string(),
        2..=6 => tr(
            locale,
            &format!("chat-date.weekday{}", date.weekday().num_days_from_monday()),
            "",
        )
        .to_string(),
        _ => date
            .format(if locale.resolved() == crate::ui::i18n::Locale::EnUs {
                "%m/%d/%Y"
            } else {
                "%d/%m/%Y"
            })
            .to_string(),
    }
}

fn contextual_message_time(message: &ChatMessage, locale: crate::ui::i18n::Locale) -> String {
    match message_day(message) {
        Some(date) if date != Local::now().date_naive() => {
            format!("{} {}", day_label(date, locale), message.time)
        }
        _ => message.time.clone(),
    }
}

impl ChatView {
    pub(super) fn render_timeline_row(
        &mut self,
        index: usize,
        group_chat: bool,
        max_width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _profile = crate::dev_profiling::profile_scope("ui.chat.message_row");
        let Some(message) = self.messages.get(index).cloned() else {
            return div().into_any_element();
        };
        // Fetch secondary resources only when a virtual row enters overscan.
        // Keyed state is released when GPUI unmounts the row.
        let resource_key = self
            .message_scroll_handle
            .rows
            .get(index)
            .map_or_else(|| hash(&message.id), |row| row.layout);
        let view = cx.entity().downgrade();
        let chat_id = self.selected_chat_id().to_owned();
        let message_id = message.id.clone();
        window.use_keyed_state(
            ("history-row-resources", resource_key as usize),
            cx,
            |_, cx| {
                cx.defer(move |app| {
                    let _ = view.update(app, |this, _| {
                        if this.selected_chat_id() == chat_id {
                            if let Some(message) =
                                this.messages.iter().find(|row| row.id == message_id)
                            {
                                this.request_protected_message_images(
                                    &chat_id,
                                    std::slice::from_ref(message),
                                );
                            }
                        }
                    });
                });
            },
        );
        let previous = index.checked_sub(1).and_then(|i| self.messages.get(i));
        let next = self.messages.get(index + 1);
        let show_last_read = self.message_scroll_handle.last_read_index == Some(index);
        let continues_previous =
            !show_last_read && previous.is_some_and(|row| continues(row, &message));
        let continues_next = self.message_scroll_handle.last_read_index != Some(index + 1)
            && next.is_some_and(|row| continues(&message, row));
        let gap = row_gap(&message, next, continues_next);
        let theme = self.theme;
        let locale = self.locale;
        let show_header = !message.mine && !continues_previous;
        let show_time = show_outgoing_time(previous, &message);
        let day = message_day(&message);
        let show_day = day.is_some() && previous.and_then(message_day) != day;
        let can_react = message.delivery_state == "sent";
        let can_hover_actions = message.delivery_state != "deleted";
        let row_id = SharedString::from(super::message_projection_key(&message));
        let author_user_id = normalize_message_sender(&message.sender_id);
        let author_display_name = message.author.clone();
        let author_is_person = !message.mine && uuid::Uuid::parse_str(&author_user_id).is_ok();
        let mentions = serde_json::from_str::<MessageContent>(&message.content_json).ok();
        let collective_mention = !message.mine
            && mentions
                .as_ref()
                .is_some_and(MessageContent::mentions_everyone);
        let mentioned_current_user = !message.mine
            && mentions
                .as_ref()
                .is_some_and(|content| content.mentions_user(&self.current_user_id));

        if group_chat && let Some(event) = meeting_event(&message) {
            let (body, icon) = if message.body
                == crate::domain::message::MEETING_MEMBER_JOINED_LABEL
                || event.get("kind").and_then(serde_json::Value::as_str) == Some("memberJoined")
            {
                (
                    tr(locale, "chat-preview.meetingMemberJoined", &message.body).to_string(),
                    "PersonAddRegular",
                )
            } else {
                event_summary(&event, &message, locale)
            };
            let tone = if theme.variant == ThemeVariant::HighContrast {
                "brand"
            } else if theme.is_dark {
                "muted"
            } else {
                "light"
            };
            return div()
                .id(row_id)
                .w_full()
                .pt(px(2.))
                .pb(px(2. + gap))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(11.))
                .line_height(px(15.))
                .text_color(theme.color("chatEventText"))
                .child(
                    div()
                        .w(px(chat_layout::AVATAR_SIZE))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .child(fluent_icon(icon, tone, 14.)),
                )
                .child(div().flex_shrink_0().child(message.time.clone()))
                .child(div().flex_1().min_w(px(0.)).child(body))
                .into_any_element();
        }

        let translation_key = translation_state_key(self.selected_chat_id(), &message.id);
        let translation_state = self.translated_messages.get(&translation_key).cloned();
        let showing_translation = translation_state
            .as_ref()
            .is_some_and(|translation| translation.show_translation);
        let rendered_content_json = translation_state
            .as_ref()
            .filter(|_| showing_translation)
            .map(|translation| translation.content_json.clone())
            .unwrap_or_else(|| message.content_json.clone());
        let (rendered_content_json, quote_metadata_key) =
            resolve_quote_message_metadata(rendered_content_json, &self.messages, locale);
        let mut body_view = message_content_view::MessageContentView {
            theme,
            locale,
            body: message.body.clone(),
            message_id: message.id.clone(),
            current_user_id: self.current_user_id.clone(),
            selection_width: 1.,
            content_json: rendered_content_json,
            outgoing: message.mine,
            attachment_names: Vec::new(),
            quote: None,
            edited: message.edited,
            format_bold_markdown: message.has_application_sender(),
            card_input_values: Default::default(),
            card_input_fields: Default::default(),
            card_busy: Default::default(),
            card_action_notes: Default::default(),
            card_local_state: Default::default(),
            card_choice_results: Default::default(),
            card_choice_queries: Default::default(),
        };
        let chat_id = self.selected_chat_id().to_owned();
        let message_id = message.id.clone();
        let (card_input_values, card_input_fields, card_busy, card_action_notes) =
            self.card_interaction_projection(&chat_id, &message, cx);
        let card_local_state = self.card_local_state_projection(&chat_id, &message.id, None, 0);
        body_view.card_input_values = card_input_values.clone();
        body_view.card_input_fields = card_input_fields.clone();
        body_view.card_busy = card_busy.clone();
        body_view.card_action_notes = card_action_notes.clone();
        body_view.card_local_state = card_local_state.clone();
        body_view.card_choice_results =
            self.card_choice_results_projection(&chat_id, &message.id, None, 0);
        body_view.card_choice_queries =
            self.card_choice_queries_projection(&chat_id, &message.id, None, 0);
        let input_chat_id = chat_id.clone();
        let input_message_id = message_id.clone();
        let action_chat_id = chat_id.clone();
        let action_message_id = message_id.clone();
        let content_layout_key = self
            .message_scroll_handle
            .content_layout_key(index)
            .unwrap_or_default();
        let content_layout_key = if quote_metadata_key == 0 {
            content_layout_key
        } else {
            hash((content_layout_key, quote_metadata_key))
        };
        let layout_cache = body_view.layout_metrics(window, cx, content_layout_key);
        let (layout_metrics, parsed_content) = {
            let cached = layout_cache.read(cx);
            (cached.metrics, std::sync::Arc::clone(&cached.content))
        };
        let media_only = layout_metrics.media_only;
        let standalone_card = layout_metrics.standalone_card;
        let has_rich_card = layout_metrics.has_rich_card;
        let max_content_width = layout_metrics.max_content_width;
        let rich_content_surface = message.has_application_sender() || has_rich_card;
        let priority_label = if message.urgent {
            Some(tr(locale, "channel-conversation.urgentTitle", "Urgente").to_uppercase())
        } else if message.important {
            Some(tr(locale, "channel-conversation.importantTitle", "Importante").to_uppercase())
        } else {
            None
        };
        let author_label_text =
            message_content_view::localize_backend_text(locale, &message.author);
        let author_label = if author_is_person {
            let author_user_id = author_user_id.clone();
            div()
                .id(SharedString::from(format!(
                    "message-author-profile-{index}"
                )))
                .text_size(px(12.))
                .text_color(theme.color("chatMessageSender"))
                .font_weight(FontWeight::NORMAL)
                .child(author_label_text)
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(theme.brand_bright)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.emit(ChatAction::OpenProfile {
                        user_id: author_user_id.clone(),
                        display_name: author_display_name.clone(),
                    });
                }))
                .into_any_element()
        } else {
            div()
                .text_size(px(12.))
                .text_color(theme.color("chatMessageSender"))
                .font_weight(FontWeight::NORMAL)
                .child(author_label_text)
                .into_any_element()
        };
        let text_color = theme.color(if message.mine {
            "messageOutgoingText"
        } else {
            "messageIncomingText"
        });
        let bubble_color =
            rgb(theme.message_bubble_background_rgb(message.mine, rich_content_surface));
        let bubble_horizontal_padding = if media_only || standalone_card {
            0.
        } else {
            30.
        };
        let minimum_bubble_width = if message.has_attachment && !media_only && !standalone_card {
            230.
        } else {
            0.
        };
        let bubble_width = fit_content_bubble_width(
            max_content_width,
            bubble_horizontal_padding,
            minimum_bubble_width,
            max_width,
        );
        body_view.selection_width = (bubble_width - bubble_horizontal_padding).max(1.);
        let message_image_cache = self.message_image_cache.clone();
        let body = body_view
            .render_with_card_interactions_in_cache(
                cx,
                &chat_id,
                &self.message_media,
                message_image_cache,
                card_input_values,
                card_input_fields,
                card_busy,
                card_action_notes,
                card_local_state,
                Some(parsed_content),
                |this, url, _| this.emit(ChatAction::OpenExternalUrl { url }),
                |this, user_id, display_name, _| {
                    this.emit(ChatAction::OpenProfile {
                        user_id,
                        display_name,
                    })
                },
                |this, message_id, cx| this.navigate_to_quoted_message(&message_id, cx),
                |this, name, cx| {
                    use crate::ui::i18n::tr;
                    this.notice = Some(format!(
                        "{}: {name}",
                        tr(this.locale, "message-content.download", "Baixar arquivo")
                    ));
                    cx.notify();
                },
                |this, request, _| this.emit(ChatAction::OpenAttachmentPreview { request }),
                |this, request, _| {
                    this.emit(ChatAction::LoadMessageImage {
                        request,
                        retry: true,
                    })
                },
                move |this, local_key, value, cx| {
                    let Some((card_index, input_id)) = local_key.split_once(':') else {
                        return;
                    };
                    let Ok(card_index) = card_index.parse::<usize>() else {
                        return;
                    };
                    this.card_input_values.insert(
                        super::card_input_state_key(
                            &input_chat_id,
                            &input_message_id,
                            card_index,
                            input_id,
                        ),
                        value,
                    );
                    cx.notify();
                },
                move |this, card_index, action, inputs, cx| {
                    let kind = action
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    if matches!(kind, "Action.ShowCard" | "Action.ToggleVisibility") {
                        this.apply_adaptive_card_local_action(
                            &action_chat_id,
                            &action_message_id,
                            card_index,
                            &action,
                        );
                        cx.notify();
                        return;
                    }
                    let state_key = super::card_action_state_key(
                        &action_chat_id,
                        &action_message_id,
                        card_index,
                    );
                    if !this.card_action_busy.insert(state_key.clone()) {
                        return;
                    }
                    this.card_action_notes.remove(&state_key);
                    this.emit(ChatAction::InvokeAdaptiveCard {
                        chat_id: action_chat_id.clone(),
                        message_id: action_message_id.clone(),
                        card_index,
                        action,
                        inputs,
                        trigger: crate::domain::card_interaction::CardInvokeTrigger::Manual,
                    });
                    cx.notify();
                },
                |this, user_id, display_name, hovered, position, cx| {
                    this.set_message_mention_profile_hover(
                        user_id,
                        display_name,
                        hovered,
                        position,
                        cx,
                    );
                },
            )
            .into_any_element();

        let bubble = div()
            .w(px(bubble_width))
            .font_family(crate::ui::theme::conversation_font_family())
            .font_weight(crate::ui::theme::conversation_font_weight())
            .text_color(text_color)
            .text_size(px(14.))
            .line_height(px(20.))
            .when(!media_only && !standalone_card, |element| {
                element
                    .px(px(15.))
                    .pt(px(6.))
                    .pb(px(10.))
                    .rounded(px(6.))
                    .when(!message.mine, |element| element.rounded_tl(px(0.)))
                    .when(message.mine, |element| element.rounded_tr(px(0.)))
                    .when(message.mine && continues_next, |element| {
                        element.rounded_br(px(0.))
                    })
                    .bg(bubble_color)
            })
            .child(body);
        let column = div()
            .relative()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.))
            .min_w(px(0.))
            .max_w(px(max_width))
            .when(message.mine, |element| element.items_end())
            .when(show_header, |element| {
                element.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::NORMAL)
                        .child(author_label)
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(contextual_message_time(&message, locale)),
                        )
                        .when_some(priority_label.clone(), |header, label| {
                            header.child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(theme.danger))
                                    .child(label),
                            )
                        }),
                )
            })
            .when(show_time, |element| {
                element.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(rgb(theme.muted))
                        .child(message.time.clone())
                        .when_some(priority_label.clone(), |row, label| {
                            row.child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(theme.danger))
                                    .child(label),
                            )
                        }),
                )
            })
            .when(
                priority_label.is_some() && !show_header && !show_time,
                |element| {
                    element.child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.danger))
                            .child(priority_label.clone().unwrap_or_default()),
                    )
                },
            )
            .child({
                let hover = cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_message_reaction_hover(index, 0, *hovered, cx);
                });
                div()
                    .relative()
                    .w(px(bubble_width))
                    .max_w(px(max_width))
                    .flex_shrink_0()
                    .child(bubble)
                    .when(
                        message.important || message.urgent || mentioned_current_user,
                        |element| {
                            element.child(
                                div()
                                    .absolute()
                                    .right(px(-18.))
                                    .top(px(8.))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(message.important || message.urgent, |markers| {
                                        markers.child(crate::ui::assets::tinted_fluent_icon(
                                            "Important16Filled",
                                            theme.danger,
                                            16.,
                                        ))
                                    })
                                    .when(mentioned_current_user, |markers| {
                                        markers.child(
                                            div()
                                                .text_size(px(13.))
                                                .line_height(px(16.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(
                                                    theme.color_rgb("messageInlineMention")
                                                ))
                                                .child(if collective_mention {
                                                    crate::ui::assets::tinted_fluent_icon(
                                                        "PeopleRegular",
                                                        theme.color_rgb("messageInlineMention"),
                                                        14.,
                                                    )
                                                    .into_any_element()
                                                } else {
                                                    div().child("@").into_any_element()
                                                }),
                                        )
                                    }),
                            )
                        },
                    )
                    .when(
                        can_hover_actions
                            && (self.message_hovered_index == Some(index)
                                || self.reaction_picker_message_index == Some(index)
                                || (self.message_actions_open
                                    && self.message_action_key.as_deref()
                                        == Some(super::message_projection_key(&message).as_str()))),
                        |element| element.child(self.render_message_reactions(index, &message, cx)),
                    )
                    .id(SharedString::from(format!("message-hover-bubble-{index}")))
                    .when(can_hover_actions, |element| element.on_hover(hover))
            })
            .when_some(
                translation_state
                    .as_ref()
                    .filter(|_| can_hover_actions)
                    .map(|translation| {
                        if translation.show_translation {
                            tr(
                                locale,
                                "message-translation.showOriginal",
                                "Tradução · Ver original",
                            )
                        } else {
                            tr(
                                locale,
                                "message-translation.showTranslation",
                                "Ver tradução",
                            )
                        }
                    }),
                |element, label| {
                    let message_id = message.id.clone();
                    element.child(
                        div()
                            .id(SharedString::from(format!(
                                "message-translation-toggle-{}",
                                message.id
                            )))
                            .px(px(7.))
                            .py(px(3.))
                            .text_size(px(9.))
                            .text_color(rgb(theme.muted))
                            .cursor_pointer()
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_message_translation(&message_id, cx);
                            })),
                    )
                },
            )
            .when(can_react, |element| {
                element.when_some(
                    message
                        .reaction
                        .as_ref()
                        .filter(|reaction| !reaction.is_empty() && message.reactions.is_empty()),
                    |element, reaction| {
                        let chips = parse_reaction_groups(reaction);
                        element.child(
                            div()
                                .pl(px(7.))
                                .pt(px(2.))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.))
                                .children(chips.into_iter().enumerate().map(
                                    |(chip_index, (reaction, count))| {
                                        div()
                                            .id(SharedString::from(format!(
                                                "message-{index}-reaction-chip-{chip_index}"
                                            )))
                                            .h(px(24.))
                                            .min_w(px(34.))
                                            .px(px(7.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(4.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgb(theme.line))
                                            .bg(rgb(theme.surface2))
                                            .text_color(rgb(theme.muted))
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .line_height(px(16.))
                                                    .child(reaction_unicode(&reaction).to_owned()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .line_height(px(12.))
                                                    .child(count.to_string()),
                                            )
                                    },
                                )),
                        )
                    },
                )
            })
            .when(can_react && !message.reactions.is_empty(), |element| {
                element.child(self.render_message_reaction_chips(index, &message, cx))
            });

        let (sender_photo, sender_presence) = if show_header {
            let profile = self.message_avatar_profiles.get(&author_user_id);
            (
                self.message_sender_photo_source(&author_user_id),
                profile
                    .map(|profile| profile.presence.as_str())
                    .filter(|presence| !presence.is_empty()),
            )
        } else {
            (None, None)
        };
        let row = div()
            .w_full()
            .flex()
            .items_start()
            .gap(px(chat_layout::AVATAR_GUTTER))
            .pb(px(gap))
            .when(message.mine, |element| element.child(div().flex_1()))
            .when(!message.mine, |element| {
                element.child(div().w(px(chat_layout::AVATAR_SIZE)).flex_shrink_0().when(
                    show_header,
                    |avatar| {
                        avatar
                            .relative()
                            .mt(px(18.))
                            .h(px(chat_layout::AVATAR_SIZE))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .rounded_full()
                                    .overflow_hidden()
                                    .bg(rgb(message.tint))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(9.))
                                    .text_color(rgb(theme.color_rgb("textOnAccent")))
                                    .font_weight(FontWeight::BOLD)
                                    .child(message.initials.clone())
                                    .when_some(sender_photo, |element, photo| {
                                        element.child(
                                            gpui::img(photo)
                                                .absolute()
                                                .top(px(0.))
                                                .left(px(0.))
                                                .size_full()
                                                .rounded_full()
                                                .object_fit(gpui::ObjectFit::Cover),
                                        )
                                    }),
                            )
                            .when_some(sender_presence, |element, presence| {
                                element.child(
                                    super::presence_badge::badge(
                                        theme,
                                        presence,
                                        super::presence_badge::PresenceBadgeVariant::ChatMessage,
                                        theme.color_rgb("surface1"),
                                    )
                                    .absolute()
                                    .right(px(-1.))
                                    .bottom(px(-1.)),
                                )
                            })
                    },
                ))
            })
            .child(column)
            .when(message.mine, |element| {
                let is_last_outgoing = !self.messages[index + 1..].iter().any(|row| {
                    row.mine && !matches!(row.delivery_state.as_str(), "system" | "deleted")
                });
                element.child(div().self_end().flex_shrink_0().mb(px(2.)).child(
                    message_delivery_status::render(
                        theme,
                        locale,
                        if message.delivery_state.is_empty() {
                            "sent"
                        } else {
                            &message.delivery_state
                        },
                        &message.read_receipt_state,
                        true,
                        is_last_outgoing,
                    ),
                ))
            })
            .when(!message.mine, |element| element.child(div().flex_1()));
        div()
            .id(row_id)
            .w_full()
            .flex()
            .flex_col()
            .when(show_day, |element| {
                element.child(
                    div()
                        .w_full()
                        .py(px(18.))
                        .text_center()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(theme.muted))
                        .child(day_label(message_day(&message).unwrap(), locale)),
                )
            })
            .when(show_last_read, |element| {
                element.child(
                    div()
                        .w_full()
                        .pl(px(chat_layout::AVATAR_SIZE + chat_layout::AVATAR_GUTTER))
                        .pt(px(7.))
                        .pb(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(20.))
                        .child(div().flex_1().h(px(1.)).bg(rgb(theme.brand_bright)))
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.brand_bright))
                                .child(tr(locale, "chat-list.lastRead", "Última lida")),
                        )
                        .child(div().flex_1().h(px(1.)).bg(rgb(theme.brand_bright))),
                )
            })
            .child(row)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_timestamps_use_the_user_locale_and_local_timezone() {
        let timestamp = "2026-12-07T13:13:49.700Z";
        let parsed = DateTime::parse_from_rfc3339(timestamp)
            .expect("fixture timestamp is valid")
            .with_timezone(&Local);
        let pt_expected = format_quote_datetime(
            parsed.date_naive(),
            parsed.time(),
            crate::ui::i18n::Locale::PtBr,
        );
        let en_expected = format_quote_datetime(
            parsed.date_naive(),
            parsed.time(),
            crate::ui::i18n::Locale::EnUs,
        );

        assert_eq!(
            format_quote_time(timestamp, crate::ui::i18n::Locale::PtBr),
            pt_expected
        );
        assert_eq!(
            format_quote_time(timestamp, crate::ui::i18n::Locale::EnUs),
            en_expected
        );
        assert!(!pt_expected.contains('T'));
        assert!(!pt_expected.ends_with('Z'));
    }

    #[test]
    fn quote_header_resolves_author_and_datetime_from_loaded_message() {
        let content_json = serde_json::json!({
            "blocks": [{
                "kind": "quote",
                "messageId": "quoted-message",
                "senderName": "Mensagem citada",
                "time": "2026-12-07T13:13:49.700Z",
                "preview": "mensagem original"
            }]
        })
        .to_string();
        let quoted = ChatMessage {
            id: "quoted-message".into(),
            created_at: "2026-12-07T13:13:49.700Z".into(),
            author: "Neverson Bento da Silva".into(),
            ..Default::default()
        };

        let (resolved, revision) = resolve_quote_message_metadata(
            content_json,
            &[quoted.clone()],
            crate::ui::i18n::Locale::PtBr,
        );
        let content = serde_json::from_str::<serde_json::Value>(&resolved).unwrap();
        let quote = &content["blocks"][0];

        assert_eq!(quote["senderName"], quoted.author);
        assert_eq!(
            quote["time"],
            quote_time_for_message(&quoted, crate::ui::i18n::Locale::PtBr).unwrap()
        );
        assert_ne!(revision, 0);
    }

    fn message(id: &str, sender: &str, time: &str) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            sender_id: sender.into(),
            date: "2026-12-10".into(),
            time: time.into(),
            ..Default::default()
        }
    }

    fn timestamped(id: &str, minute: u8) -> ChatMessage {
        let mut row = message(id, "alice", "12:00");
        row.created_at = format!("2026-12-10T12:{minute:02}:00Z");
        row
    }

    #[test]
    fn prepend_and_tail_eviction_preserve_message_identity_and_intra_row_offset() {
        let mut timeline = MessageTimeline::new();
        let mut rows = (40..140)
            .map(|id| message(&format!("{id:06}"), "alice", "12:00"))
            .collect::<Vec<_>>();
        timeline.sync(&rows);
        timeline.scroll_to_item_offset(25, px(17.));
        let anchor = rows[25].id.clone();
        let mut older = (0..40)
            .map(|id| message(&format!("{id:06}"), "alice", "12:00"))
            .collect::<Vec<_>>();
        older.append(&mut rows);
        older.truncate(120);
        timeline.sync(&older);
        let (index, offset) = timeline.logical_scroll_top();
        assert_eq!(older[index].id, anchor);
        assert_eq!(offset, px(17.));
        // Reactions and media remeasurement must keep the same logical anchor.
        older[index - 1].body = "updated rich text above viewport".into();
        timeline.sync(&older);
        assert_eq!(timeline.logical_scroll_top(), (index, offset));
    }

    #[test]
    fn fit_content_uses_max_content_then_clamps_to_available_width() {
        // The first argument is the shaped max-content width. The min-content
        // width (the longest unbreakable word) must not become the bubble width
        // while there is room for the complete line.
        assert_eq!(fit_content_bubble_width(260., 30., 0., 500.), 290.);
        assert_eq!(fit_content_bubble_width(260., 30., 0., 180.), 180.);
        assert_eq!(fit_content_bubble_width(80., 30., 230., 500.), 230.);
    }

    #[test]
    fn content_layout_generation_tracks_text_markup_and_sender_format() {
        let mut first = message("same", "alice", "12:00");
        first.body = "Victor de Oliveira Goncalves".into();
        let original = RowStamp::for_message(&first).content_layout;

        first.body.push('!');
        assert_ne!(RowStamp::for_message(&first).content_layout, original);
        first.body.pop();
        first.content_json = r#"{"blocks":[{"kind":"styledText"}]}"#.into();
        assert_ne!(RowStamp::for_message(&first).content_layout, original);
    }

    #[test]
    fn last_read_boundary_handles_pages_unknown_horizons_and_non_messages() {
        let marker = DateTime::parse_from_rfc3339("2026-12-10T12:01:00Z").ok();
        let read = timestamped("read", 1);
        let incoming = timestamped("incoming", 5);
        let mut own = timestamped("own", 2);
        own.mine = true;
        let mut deleted = timestamped("deleted", 3);
        deleted.delivery_state = "deleted".into();
        let mut system = timestamped("system", 4);
        system.delivery_state = "system".into();
        let mut meeting = timestamped("meeting", 4);
        meeting.content_json = r#"{"meetingEvent":{"kind":"call"}}"#.into();
        let rows = [
            read.clone(),
            own,
            deleted,
            system,
            meeting,
            incoming.clone(),
        ];
        assert_eq!(last_read_index(&rows, marker), Some(5));
        assert_eq!(last_read_index(&[incoming], marker), Some(0));
        assert_eq!(last_read_index(&[read], marker), None);
        assert_eq!(last_read_index(&rows, None), None);
    }

    #[test]
    fn last_read_boundary_recalculates_after_prepend_and_remeasures_row() {
        let mut timeline = MessageTimeline::new();
        let rows = [timestamped("first-unread", 2), timestamped("later", 3)];
        timeline.sync(&rows);
        let original = timeline.rows[0];
        timeline.set_read_marker(Some("2026-12-10T12:01:00Z"), &rows);
        assert_eq!(timeline.last_read_index, Some(0));
        assert_ne!(timeline.rows[0].layout, original.layout);
        let mut prepended = vec![timestamped("read", 1)];
        prepended.extend(rows);
        timeline.sync(&prepended);
        assert_eq!(timeline.last_read_index, Some(1));
        timeline.set_read_marker(None, &prepended);
        assert_eq!(timeline.last_read_index, None);
    }

    #[test]
    fn last_read_opening_snapshot_survives_read_updates_and_resets_on_switch() {
        use crate::ui::{chat::ConversationViewModel, i18n::Locale};
        use std::{collections::HashSet, sync::Arc};
        let catalog = |read_at: &str| {
            vec![Arc::new(ConversationViewModel {
                chat_id: "chat".into(),
                last_read_at: read_at.into(),
                unread: "1".into(),
                ..Default::default()
            })]
        };
        let mut view = ChatView::new(crate::ui::theme::Theme::dark(), Locale::PtBr);
        view.set_authenticated(true);
        view.set_catalog_projection(
            Some(catalog("2026-12-10T12:01:00Z")),
            None,
            Arc::new(HashSet::new()),
        );
        // Also covers opening from outside the list before backend selection arrives.
        view.mark_opened_chat_read("chat");
        view.set_selected_chat(Some("chat".into()));
        view.set_messages(vec![timestamped("read", 1), timestamped("new", 2)]);
        assert_eq!(view.message_scroll_handle.last_read_index, Some(1));
        view.set_catalog_projection(
            Some(catalog("2026-12-10T12:02:00Z")),
            None,
            Arc::new(HashSet::new()),
        );
        assert_eq!(view.message_scroll_handle.last_read_index, Some(1));
        view.set_selected_chat(Some("other".into()));
        view.set_selected_chat(Some("chat".into()));
        view.set_messages(vec![timestamped("read", 1), timestamped("new", 2)]);
        assert_eq!(view.message_scroll_handle.last_read_index, None);
        view.set_authenticated(false);
        assert!(view.read_boundary_chat_id.is_none());
        assert!(view.message_scroll_handle.read_at.is_none());
    }

    #[test]
    fn group_uses_adjacent_rows_across_pages_and_breaks_on_system_or_deleted() {
        let older_page_last = message("1", "8:orgid:ALICE", "12:03");
        let newer_page_first = message("2", "alice", "12:08");
        assert!(continues(&older_page_last, &newer_page_first));
        assert_eq!(row_gap(&older_page_last, Some(&newer_page_first), true), 2.);
        assert!(!continues(&newer_page_first, &older_page_last));
        assert!(!continues(
            &older_page_last,
            &message("3", "alice", "12:09")
        ));
        assert!(!continues(&older_page_last, &message("3", "bob", "12:08")));

        let mut event = newer_page_first.clone();
        event.content_json = r#"{"meetingEvent":{"kind":"call"}}"#.into();
        assert!(!continues(&older_page_last, &event));
        assert_eq!(row_gap(&event, Some(&event), false), 8.);
        let mut deleted = newer_page_first.clone();
        deleted.delivery_state = "deleted".into();
        assert!(!continues(&older_page_last, &deleted));
        assert_eq!(row_gap(&older_page_last, Some(&deleted), false), 12.);
    }

    #[test]
    fn own_time_is_per_displayed_minute_not_per_group() {
        let mut first = message("1", "self", "12:01");
        first.mine = true;
        let mut same = message("2", "self", "12:01");
        same.mine = true;
        assert!(show_outgoing_time(None, &first));
        assert!(!show_outgoing_time(Some(&first), &same));
        same.time = "12:03".into();
        assert!(continues(&first, &same));
        assert!(show_outgoing_time(Some(&first), &same));
    }

    #[test]
    fn list_keeps_anchor_when_older_page_is_prepended_and_tail_trimmed() {
        let mut timeline = MessageTimeline::new();
        let messages = [
            message("1", "alice", "12:01"),
            message("2", "alice", "12:02"),
            message("3", "alice", "12:03"),
            message("4", "alice", "12:04"),
        ];
        timeline.sync(&messages[1..]);
        timeline.scroll_to_item_offset(1, px(3.));
        timeline.sync(&messages[..3]);
        assert_eq!(timeline.list.item_count(), 3);
        assert_eq!(timeline.logical_scroll_top(), (2, px(3.)));
    }
}
