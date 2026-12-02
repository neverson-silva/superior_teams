use std::{future::Future, pin::Pin};

use crate::{
    domain::message::{
        ChatMember, ChatMessageSearchPage, ChatTab, ChatUnreadState, Conversation, CreateChatInput,
        Message, SavedMessage,
    },
    domain::message_content::OutgoingBlock,
    errors::AppError,
};

pub type RemoteFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>;

#[derive(Debug)]
pub struct RemoteUser {
    pub id: String,
}

#[derive(Debug)]
pub struct RemoteChatPage {
    pub conversations: Vec<Conversation>,
    pub next_link: Option<String>,
    pub display_user_id: Option<String>,
}

#[derive(Debug)]
pub struct RemoteMessagePage {
    pub messages: Vec<Message>,
    pub next_link: Option<String>,
}

/// Remote operations the MessageEngine needs, independent of Graph or authentication details.
pub trait MessageRemote: Clone + Send + Sync + 'static {
    fn current_user(&self) -> RemoteFuture<'_, RemoteUser>;

    fn chat_details(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Conversation>;

    fn list_chats(
        &self,
        current_user_id: String,
        next_link: Option<String>,
    ) -> RemoteFuture<'_, RemoteChatPage>;

    fn chat_unread_states(
        &self,
        current_user_id: String,
        chat_ids: Vec<String>,
    ) -> RemoteFuture<'_, Vec<ChatUnreadState>>;

    fn list_saved_messages(&self) -> RemoteFuture<'_, Vec<SavedMessage>>;

    fn allow_priority_messages(&self) -> RemoteFuture<'_, bool>;

    fn set_saved_message(
        &self,
        conversation_id: String,
        root_id: String,
        message_id: String,
        saved: bool,
    ) -> RemoteFuture<'_, ()>;

    fn search_chat_messages(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<'_, ChatMessageSearchPage>;

    fn search_message_context(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Vec<Message>>;

    fn chat_members(&self, chat_id: String) -> RemoteFuture<'_, Vec<ChatMember>>;

    fn chat_call_targets(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Vec<String>> {
        let _ = (chat_id, current_user_id);
        Box::pin(async {
            Err(AppError::new(
                "chat_call_unavailable",
                "Não foi possível obter os endereços das pessoas para iniciar a chamada.",
            ))
        })
    }

    fn chat_tabs(&self, chat_id: String) -> RemoteFuture<'_, Vec<ChatTab>>;

    fn add_chat_website_tab(
        &self,
        chat_id: String,
        display_name: String,
        website_url: String,
    ) -> RemoteFuture<'_, ChatTab>;

    fn delete_chat_tab(&self, chat_id: String, tab_id: String) -> RemoteFuture<'_, ()>;

    fn create_chat(
        &self,
        current_user_id: String,
        input: CreateChatInput,
    ) -> RemoteFuture<'_, Conversation>;

    fn rename_group_chat(&self, chat_id: String, topic: String) -> RemoteFuture<'_, String>;

    fn remove_group_chat_member(&self, chat_id: String, user_id: String) -> RemoteFuture<'_, ()>;

    fn add_group_chat_member(
        &self,
        chat_id: String,
        user_id: String,
        share_history: bool,
        add_as_guest: bool,
    ) -> RemoteFuture<'_, ()>;

    fn latest_messages(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage>;

    fn older_messages(
        &self,
        next_link: String,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage>;

    fn send_message(&self, chat_id: String, content: String) -> RemoteFuture<'_, Message>;

    fn send_rich_message(
        &self,
        chat_id: String,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
    ) -> RemoteFuture<'_, Message>;

    fn mark_chat_unread(
        &self,
        chat_id: String,
        current_user_id: String,
        last_message_read_date_time: Option<String>,
    ) -> RemoteFuture<'_, ()>;

    fn set_chat_hidden(
        &self,
        chat_id: String,
        current_user_id: String,
        hidden: bool,
    ) -> RemoteFuture<'_, ()>;

    fn clear_chat_history(
        &self,
        chat_id: String,
        cleared_until_ms: i64,
    ) -> RemoteFuture<'_, ()>;

    fn set_chat_muted(&self, chat_id: String, muted: bool) -> RemoteFuture<'_, ()>;

    fn chat_muted(&self, chat_id: String) -> RemoteFuture<'_, bool>;

    fn pinned_chat_message_ids(&self, chat_id: String) -> RemoteFuture<'_, Vec<String>>;

    fn set_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> RemoteFuture<'_, ()>;

    fn chat_message_by_id(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Message>;

    fn change_message_reaction(
        &self,
        chat_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
    ) -> RemoteFuture<'_, ()>;

    fn edit_message(&self, message: &Message, body: String) -> RemoteFuture<'_, ()>;

    fn set_message_important(&self, message: Message, important: bool)
    -> RemoteFuture<'_, Message>;

    fn delete_message(
        &self,
        user_id: String,
        chat_id: String,
        message_id: String,
    ) -> RemoteFuture<'_, ()>;

    fn restore_message(
        &self,
        user_id: String,
        chat_id: String,
        message_id: String,
    ) -> RemoteFuture<'_, Message>;

    fn hosted_image(
        &self,
        chat_id: String,
        message_id: String,
        hosted_id: String,
    ) -> RemoteFuture<'_, Vec<u8>>;

    fn teams_image(&self, chat_id: String, url: String) -> RemoteFuture<'_, (Vec<u8>, String)>;
}
