use std::{collections::HashMap, mem::size_of, sync::Mutex};

use serde::Serialize;
use serde_json::Value;

use crate::domain::{message::Message, message_content::MessageBlock};

pub const DEFAULT_MESSAGE_CACHE_BUDGET_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageCacheStats {
    pub budget_bytes: usize,
    pub used_bytes: usize,
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub skipped_oversize: u64,
}

struct Entry {
    message: Message,
    bytes: usize,
    last_used: u64,
}

#[derive(Default)]
struct ChatEntries {
    messages: HashMap<String, Entry>,
}

#[derive(Default)]
struct State {
    chats: HashMap<String, ChatEntries>,
    entry_count: usize,
    used_bytes: usize,
    clock: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
    skipped_oversize: u64,
}

/// A process-local decoded-message cache. The local database remains the durable source of truth.
pub struct MessageLru {
    budget_bytes: usize,
    state: Mutex<State>,
}

impl Default for MessageLru {
    fn default() -> Self {
        Self::new(DEFAULT_MESSAGE_CACHE_BUDGET_BYTES)
    }
}

impl MessageLru {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes: budget_bytes.max(1),
            state: Mutex::new(State::default()),
        }
    }

    pub fn insert(&self, message: Message) {
        // A nested index lets lookups use &str directly. A single composite
        // String key forced a pair of temporary String allocations per hit.
        // Charge both IDs per entry even though the chat ID is shared by the
        // nested index. This keeps the budget conservative and predictable.
        let bytes = estimated_message_bytes(&message).saturating_add(
            size_of::<Entry>()
                + 2 * size_of::<String>()
                + message.chat_id.capacity()
                + message.id.capacity()
                + 96,
        );
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.clock = state.clock.wrapping_add(1);
        let now = state.clock;
        let previous = state
            .chats
            .get_mut(message.chat_id.as_str())
            .and_then(|chat| chat.messages.remove(message.id.as_str()));
        if let Some(previous) = previous {
            state.used_bytes = state.used_bytes.saturating_sub(previous.bytes);
            state.entry_count = state.entry_count.saturating_sub(1);
            if state
                .chats
                .get(message.chat_id.as_str())
                .is_some_and(|chat| chat.messages.is_empty())
            {
                state.chats.remove(message.chat_id.as_str());
            }
        }
        if bytes > self.budget_bytes {
            state.skipped_oversize = state.skipped_oversize.saturating_add(1);
            return;
        }
        while state.used_bytes.saturating_add(bytes) > self.budget_bytes {
            // Scanning only happens under budget pressure. This avoids a
            // second ordered index that duplicates every key and churns a
            // tree node on every cache hit.
            let oldest = state
                .chats
                .iter()
                .flat_map(|(chat_id, chat)| {
                    chat.messages
                        .iter()
                        .map(move |(message_id, entry)| (entry.last_used, chat_id, message_id))
                })
                .min_by_key(|(last_used, _, _)| *last_used)
                .map(|(_, chat_id, message_id)| (chat_id.clone(), message_id.clone()));
            let Some(oldest) = oldest else {
                break;
            };
            let (evicted, chat_is_empty) = if let Some(chat) = state.chats.get_mut(&oldest.0) {
                let evicted = chat.messages.remove(&oldest.1);
                (evicted, chat.messages.is_empty())
            } else {
                (None, false)
            };
            if let Some(entry) = evicted {
                state.used_bytes = state.used_bytes.saturating_sub(entry.bytes);
                state.entry_count = state.entry_count.saturating_sub(1);
                state.evictions = state.evictions.saturating_add(1);
            }
            if chat_is_empty {
                state.chats.remove(&oldest.0);
            }
        }
        let chat = state.chats.entry(message.chat_id.clone()).or_default();
        chat.messages.insert(
            message.id.clone(),
            Entry {
                message,
                bytes,
                last_used: now,
            },
        );
        state.used_bytes = state.used_bytes.saturating_add(bytes);
        state.entry_count = state.entry_count.saturating_add(1);
    }

    pub fn get(&self, chat_id: &str, message_id: &str) -> Option<Message> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.clock = state.clock.wrapping_add(1);
        let now = state.clock;
        if let Some(entry) = state
            .chats
            .get_mut(chat_id)
            .and_then(|chat| chat.messages.get_mut(message_id))
        {
            entry.last_used = now;
            let message = entry.message.clone();
            state.hits = state.hits.saturating_add(1);
            return Some(message);
        }
        state.misses = state.misses.saturating_add(1);
        None
    }

    pub fn stats(&self) -> MessageCacheStats {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        MessageCacheStats {
            budget_bytes: self.budget_bytes,
            used_bytes: state.used_bytes,
            entries: state.entry_count,
            hits: state.hits,
            misses: state.misses,
            evictions: state.evictions,
            skipped_oversize: state.skipped_oversize,
        }
    }

    pub fn remove(&self, chat_id: &str, message_id: &str) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let removed = state
            .chats
            .get_mut(chat_id)
            .and_then(|chat| chat.messages.remove(message_id));
        if let Some(entry) = removed {
            state.used_bytes = state.used_bytes.saturating_sub(entry.bytes);
            state.entry_count = state.entry_count.saturating_sub(1);
            let chat_is_empty = state
                .chats
                .get(chat_id)
                .is_some_and(|chat| chat.messages.is_empty());
            if chat_is_empty {
                state.chats.remove(chat_id);
            }
        }
    }

    pub fn remove_chat(&self, chat_id: &str) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(chat) = state.chats.remove(chat_id) {
            let removed_entries = chat.messages.len();
            let removed_bytes = chat
                .messages
                .values()
                .map(|entry| entry.bytes)
                .sum::<usize>();
            state.entry_count = state.entry_count.saturating_sub(removed_entries);
            state.used_bytes = state.used_bytes.saturating_sub(removed_bytes);
        }
    }

    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.chats.clear();
        state.entry_count = 0;
        state.used_bytes = 0;
    }
}

fn estimated_message_bytes(message: &Message) -> usize {
    let mut bytes = size_of::<Message>()
        + message.id.capacity()
        + message.chat_id.capacity()
        + message.sender_name.capacity()
        + message.body.capacity()
        + message.created_at.capacity()
        + message.delivery_state.capacity()
        + message.sender_id.as_ref().map_or(0, String::capacity)
        + message.modified_at.as_ref().map_or(0, String::capacity);
    bytes += message.reactions.capacity() * size_of::<crate::domain::message::MessageReaction>();
    for reaction in &message.reactions {
        bytes += reaction.reaction_type.capacity();
        bytes += reaction.people.capacity() * size_of::<crate::domain::message::ReactionPerson>();
        for person in &reaction.people {
            bytes += person.id.capacity()
                + person.display_name.as_ref().map_or(0, String::capacity)
                + person.reacted_at.as_ref().map_or(0, String::capacity);
        }
        bytes += reaction
            .custom_content_id
            .as_ref()
            .map_or(0, String::capacity)
            + reaction.display_name.as_ref().map_or(0, String::capacity);
    }
    bytes += estimated_blocks_bytes(&message.content.blocks, message.content.blocks.capacity());
    bytes += message.content.attachments.capacity() * size_of::<Value>()
        + message.content.mentions.capacity() * size_of::<Value>();
    for value in message
        .content
        .attachments
        .iter()
        .chain(message.content.mentions.iter())
    {
        bytes += estimated_json_bytes(value);
    }
    bytes
}

fn estimated_blocks_bytes(blocks: &[MessageBlock], capacity: usize) -> usize {
    capacity * size_of::<MessageBlock>()
        + blocks
            .iter()
            .map(|block| match block {
                MessageBlock::Text { text } => text.capacity(),
                MessageBlock::StyledText { text, style } => {
                    text.capacity()
                        + style.color.as_ref().map_or(0, String::capacity)
                        + style.background_color.as_ref().map_or(0, String::capacity)
                        + style.baseline.as_ref().map_or(0, String::capacity)
                }
                MessageBlock::InlineCode { code } => code.capacity(),
                MessageBlock::HorizontalRule => 0,
                MessageBlock::BlockQuote { blocks } => {
                    estimated_blocks_bytes(blocks, blocks.capacity())
                }
                MessageBlock::Table { rows } => {
                    rows.capacity() * size_of::<Vec<Vec<MessageBlock>>>()
                        + rows
                            .iter()
                            .map(|row| {
                                row.capacity() * size_of::<Vec<MessageBlock>>()
                                    + row
                                        .iter()
                                        .map(|cell| estimated_blocks_bytes(cell, cell.capacity()))
                                        .sum::<usize>()
                            })
                            .sum::<usize>()
                }
                MessageBlock::Carousel { pages, .. } => {
                    pages.capacity() * size_of::<Vec<MessageBlock>>()
                        + pages
                            .iter()
                            .map(|page| estimated_blocks_bytes(page, page.capacity()))
                            .sum::<usize>()
                }
                MessageBlock::Chart {
                    title,
                    chart_type,
                    points,
                } => {
                    title.capacity()
                        + chart_type.capacity()
                        + points.capacity()
                            * size_of::<crate::domain::message_content::MessageChartPoint>()
                        + points
                            .iter()
                            .map(|point| {
                                point.label.capacity()
                                    + point.series.as_ref().map_or(0, String::capacity)
                                    + point.color.as_ref().map_or(0, String::capacity)
                            })
                            .sum::<usize>()
                }
                MessageBlock::Mention { text, user_id } => {
                    text.capacity() + user_id.as_ref().map_or(0, String::capacity)
                }
                MessageBlock::List { items, .. } => {
                    items.capacity() * size_of::<crate::domain::message_content::MessageListItem>()
                        + items
                            .iter()
                            .map(|item| {
                                estimated_blocks_bytes(&item.blocks, item.blocks.capacity())
                            })
                            .sum::<usize>()
                }
                MessageBlock::Link { text, url } => text.capacity() + url.capacity(),
                MessageBlock::Quote {
                    message_id,
                    sender_name,
                    time,
                    preview,
                    media,
                } => {
                    message_id.capacity()
                        + sender_name.as_ref().map_or(0, String::capacity)
                        + time.as_ref().map_or(0, String::capacity)
                        + preview.capacity()
                        + estimated_blocks_bytes(media, media.capacity())
                }
                MessageBlock::Code { language, code } => language.capacity() + code.capacity(),
                MessageBlock::Card {
                    title,
                    blocks,
                    actions,
                    document,
                } => {
                    title.capacity()
                        + estimated_blocks_bytes(blocks, blocks.capacity())
                        + document
                            .as_ref()
                            .and_then(|document| serde_json::to_vec(document).ok())
                            .map_or(0, |bytes| bytes.len())
                        + actions.capacity() * size_of::<crate::domain::message_content::CardLink>()
                        + actions
                            .iter()
                            .map(|action| action.label.capacity() + action.url.capacity())
                            .sum::<usize>()
                }
                MessageBlock::Image { source, alt, .. } => {
                    alt.capacity()
                        + match source {
                            crate::domain::message_content::ImageSource::Hosted { id } => {
                                id.capacity()
                            }
                            crate::domain::message_content::ImageSource::Teams { url }
                            | crate::domain::message_content::ImageSource::Public { url } => {
                                url.capacity()
                            }
                            crate::domain::message_content::ImageSource::Unavailable => 0,
                        }
                }
            })
            .sum::<usize>()
}

fn estimated_json_bytes(value: &Value) -> usize {
    match value {
        Value::String(value) => value.capacity(),
        Value::Array(values) => {
            values.capacity() * size_of::<Value>()
                + values.iter().map(estimated_json_bytes).sum::<usize>()
        }
        Value::Object(values) => values
            .iter()
            .map(|(key, value)| key.capacity() + size_of::<Value>() + estimated_json_bytes(value))
            .sum(),
        _ => size_of::<Value>(),
    }
}
