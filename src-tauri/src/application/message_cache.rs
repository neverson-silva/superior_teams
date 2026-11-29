use std::{
    collections::{BTreeMap, HashMap},
    mem::size_of,
    sync::Mutex,
};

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

#[derive(Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
struct Key(String, String);

struct Entry {
    message: Message,
    bytes: usize,
    last_used: u64,
}

#[derive(Default)]
struct State {
    entries: HashMap<Key, Entry>,
    recency: BTreeMap<(u64, Key), ()>,
    used_bytes: usize,
    clock: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
    skipped_oversize: u64,
}

/// A process-local decoded-message cache. Turso remains the durable source of truth.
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
        let key = Key(message.chat_id.clone(), message.id.clone());
        // Include duplicated lookup keys and collection bookkeeping in the budget estimate.
        let bytes = estimated_message_bytes(&message).saturating_add(
            size_of::<Entry>() + size_of::<Key>() + 2 * (key.0.capacity() + key.1.capacity()) + 96,
        );
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.clock = state.clock.wrapping_add(1);
        let now = state.clock;
        if let Some(previous) = state.entries.remove(&key) {
            state.used_bytes = state.used_bytes.saturating_sub(previous.bytes);
            state.recency.remove(&(previous.last_used, key.clone()));
        }
        if bytes > self.budget_bytes {
            state.skipped_oversize = state.skipped_oversize.saturating_add(1);
            return;
        }
        while state.used_bytes.saturating_add(bytes) > self.budget_bytes {
            let Some(((stamp, oldest), ())) = state.recency.pop_first() else {
                break;
            };
            let _ = stamp;
            if let Some(entry) = state.entries.remove(&oldest) {
                state.used_bytes = state.used_bytes.saturating_sub(entry.bytes);
                state.evictions = state.evictions.saturating_add(1);
            }
        }
        state.used_bytes = state.used_bytes.saturating_add(bytes);
        state.recency.insert((now, key.clone()), ());
        state.entries.insert(
            key,
            Entry {
                message,
                bytes,
                last_used: now,
            },
        );
    }

    pub fn get(&self, chat_id: &str, message_id: &str) -> Option<Message> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.clock = state.clock.wrapping_add(1);
        let now = state.clock;
        let key = Key(chat_id.to_owned(), message_id.to_owned());
        if let Some(entry) = state.entries.get_mut(&key) {
            let previous = entry.last_used;
            entry.last_used = now;
            let message = entry.message.clone();
            state.recency.remove(&(previous, key.clone()));
            state.recency.insert((now, key), ());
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
            entries: state.entries.len(),
            hits: state.hits,
            misses: state.misses,
            evictions: state.evictions,
            skipped_oversize: state.skipped_oversize,
        }
    }

    pub fn remove(&self, chat_id: &str, message_id: &str) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let key = Key(chat_id.to_owned(), message_id.to_owned());
        if let Some(entry) = state.entries.remove(&key) {
            state.recency.remove(&(entry.last_used, key));
            state.used_bytes -= entry.bytes;
        }
    }

    pub fn remove_chat(&self, chat_id: &str) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let keys: Vec<Key> = state
            .entries
            .keys()
            .filter(|key| key.0 == chat_id)
            .cloned()
            .collect();
        for key in keys {
            if let Some(entry) = state.entries.remove(&key) {
                state.recency.remove(&(entry.last_used, key));
                state.used_bytes = state.used_bytes.saturating_sub(entry.bytes);
            }
        }
    }

    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.entries.clear();
        state.recency.clear();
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
