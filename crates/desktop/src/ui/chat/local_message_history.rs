use std::collections::VecDeque;

use super::{ChatMessage, message_projection_key};

const LOCAL_HISTORY_BYTES: usize = 8 * 1024 * 1024;
const LOCAL_HISTORY_CHATS: usize = 16;
const LOCAL_HISTORY_MESSAGES_PER_CHAT: usize = 100;

/// Session-only history for demonstration chats, which have no account database.
#[derive(Default)]
pub(super) struct LocalMessageHistory {
    chats: VecDeque<(String, Vec<ChatMessage>)>,
}

impl LocalMessageHistory {
    pub(super) fn get(&self, chat_id: &str) -> &[ChatMessage] {
        self.chats
            .iter()
            .find(|(id, _)| id == chat_id)
            .map_or(&[], |(_, messages)| messages.as_slice())
    }

    pub(super) fn clear(&mut self) {
        self.chats.clear();
    }

    pub(super) fn remove(&mut self, chat_id: &str) {
        self.chats.retain(|(id, _)| id != chat_id);
    }

    pub(super) fn remove_message(&mut self, chat_id: &str, message_id: &str) {
        if let Some((_, messages)) = self.chats.iter_mut().find(|(id, _)| id == chat_id) {
            messages.retain(|message| message_projection_key(message) != message_id);
        }
    }

    pub(super) fn upsert(&mut self, chat_id: &str, incoming: &[ChatMessage]) {
        let (_, mut messages) = self
            .chats
            .iter()
            .position(|(id, _)| id == chat_id)
            .and_then(|index| self.chats.remove(index))
            .unwrap_or_default();

        let mut bytes = chat_id.len()
            + messages
                .iter()
                .map(ChatMessage::estimated_bytes)
                .sum::<usize>();
        let mut resident = self
            .chats
            .iter()
            .map(|(id, items)| {
                id.capacity()
                    + items
                        .iter()
                        .map(ChatMessage::estimated_bytes)
                        .sum::<usize>()
            })
            .sum::<usize>();
        for message in incoming
            .iter()
            .rev()
            .take(LOCAL_HISTORY_MESSAGES_PER_CHAT)
            .rev()
        {
            let size = message.estimated_bytes();
            if chat_id.len().saturating_add(size) > LOCAL_HISTORY_BYTES {
                continue;
            }
            let id = message_projection_key(message);
            if let Some(index) = messages
                .iter()
                .position(|row| message_projection_key(row) == id)
            {
                bytes -= messages.remove(index).estimated_bytes();
            }
            while messages.len() >= LOCAL_HISTORY_MESSAGES_PER_CHAT
                || bytes + size > LOCAL_HISTORY_BYTES
            {
                bytes -= messages.remove(0).estimated_bytes();
            }
            while self.chats.len() >= LOCAL_HISTORY_CHATS
                || resident + bytes + size > LOCAL_HISTORY_BYTES
            {
                let (id, items) = self
                    .chats
                    .pop_front()
                    .expect("only older chats exceed the budget");
                resident -= id.capacity()
                    + items
                        .iter()
                        .map(ChatMessage::estimated_bytes)
                        .sum::<usize>();
            }
            messages.push(message.clone());
            bytes += size;
        }
        messages.sort_by(super::compare_message_timeline);
        if !messages.is_empty() {
            self.chats.push_back((chat_id.to_owned(), messages));
        }
    }
}
