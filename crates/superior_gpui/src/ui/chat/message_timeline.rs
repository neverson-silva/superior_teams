use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use chrono::{DateTime, Local};
use gpui::{
    AnyElement, Context, FontWeight, ListAlignment, ListOffset, ListState, Pixels, Point,
    SharedString, Window, div, prelude::*, px, rgb,
};

use super::{
    ChatAction, ChatMessage, ChatView, message_content_view, message_delivery_status,
    normalize_message_sender,
};
use crate::domain::message::reaction_unicode;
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RowStamp {
    id: u64,
    layout: u64,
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
        let layout = hash((
            &message.created_at,
            &message.date,
            &message.time,
            &message.sender_id,
            &message.author,
            &message.body,
            &message.content_json,
            message.mine,
            message.has_attachment,
            (&message.reaction, reaction_layout),
            &message.delivery_state,
            &message.read_receipt_state,
        ));
        Self { id, layout }
    }
}

impl MessageTimeline {
    pub(super) fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            rows: Vec::new(),
        }
    }

    pub(super) fn sync(&mut self, messages: &[ChatMessage]) {
        let new_rows = messages
            .iter()
            .map(RowStamp::for_message)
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
        2.
    } else {
        12.
    }
}

pub(super) fn show_outgoing_time(previous: Option<&ChatMessage>, message: &ChatMessage) -> bool {
    message.mine
        && previous
            .is_none_or(|row| !row.mine || row.date != message.date || row.time != message.time)
}

impl ChatView {
    pub(super) fn render_timeline_row(
        &mut self,
        index: usize,
        group_chat: bool,
        max_width: f32,
        sender_photos: &HashMap<String, gpui::ImageSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(message) = self.messages.get(index).cloned() else {
            return div().into_any_element();
        };
        let previous = index
            .checked_sub(1)
            .and_then(|i| self.messages.get(i).cloned());
        let next = self.messages.get(index + 1).cloned();
        let continues_previous = previous
            .as_ref()
            .is_some_and(|row| continues(row, &message));
        let continues_next = next.as_ref().is_some_and(|row| continues(&message, row));
        let gap = row_gap(&message, next.as_ref(), continues_next);
        let theme = self.theme;
        let locale = self.locale;
        let show_header = !message.mine && !continues_previous;
        let show_time = show_outgoing_time(previous.as_ref(), &message);
        let can_react = message.delivery_state == "sent";
        let row_id = SharedString::from(format!("chat-message-row-{index}"));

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

        let body_view = message_content_view::MessageContentView {
            theme,
            locale,
            body: message.body.clone(),
            message_id: message.id.clone(),
            content_json: message.content_json.clone(),
            outgoing: message.mine,
            attachment_names: Vec::new(),
            quote: None,
            edited: false,
            format_bold_markdown: message.has_application_sender(),
        };
        let (media_only, standalone_card, has_rich_card, intrinsic_width) =
            body_view.layout_metrics(window);
        let rich_content_surface = message.has_application_sender() || has_rich_card;
        let text_color = theme.color(if message.mine {
            "messageOutgoingText"
        } else {
            "messageIncomingText"
        });
        let bubble_color =
            rgb(theme.message_bubble_background_rgb(message.mine, rich_content_surface));
        let bubble_width = if media_only || standalone_card {
            intrinsic_width
        } else {
            intrinsic_width + 30.
        }
        .max(
            if message.has_attachment && !media_only && !standalone_card {
                230.
            } else {
                0.
            },
        )
        .min(max_width);
        let message_image_cache = self.message_image_cache.clone();
        let body = body_view
            .render_with_parsed_media_in_cache(
                cx,
                self.selected_chat_id(),
                &self.message_media,
                message_image_cache,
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
            )
            .into_any_element();

        let bubble = div()
            .w(px(bubble_width))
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
                    .when(message.important, |element| {
                        element
                            .border_1()
                            .border_color(theme.color("warningBorder"))
                    })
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
                        .child(div().text_size(px(12.)).text_color(rgb(theme.text)).child(
                            message_content_view::localize_backend_text(locale, &message.author),
                        ))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(message.time.clone()),
                        ),
                )
            })
            .when(show_time, |element| {
                element.child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(rgb(theme.muted))
                        .child(message.time.clone()),
                )
            })
            .child({
                let hover = cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.message_hovered_index = Some(index);
                    } else if this.message_hovered_index == Some(index) {
                        this.message_hovered_index = None;
                    }
                    cx.notify();
                });
                div()
                    .relative()
                    .w(px(bubble_width))
                    .max_w(px(max_width))
                    .flex_shrink_0()
                    .child(bubble)
                    .when(
                        self.message_hovered_index == Some(index)
                            || self.reaction_picker_message_index == Some(index),
                        |element| element.child(self.render_message_reactions(index, &message, cx)),
                    )
                    .id(SharedString::from(format!("message-hover-bubble-{index}")))
                    .on_hover(hover)
            })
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

        let sender_photo = show_header
            .then(|| {
                sender_photos
                    .get(&normalize_message_sender(&message.sender_id))
                    .cloned()
            })
            .flatten();
        div()
            .id(row_id)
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
                            .rounded_full()
                            .overflow_hidden()
                            .bg(rgb(message.tint))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.))
                            .text_color(rgb(0xffffff))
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
                            })
                    },
                ))
            })
            .child(column)
            .when(message.mine, |element| {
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
                    ),
                ))
            })
            .when(!message.mine, |element| element.child(div().flex_1()))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, sender: &str, time: &str) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            sender_id: sender.into(),
            date: "2026-12-10".into(),
            time: time.into(),
            ..Default::default()
        }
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
