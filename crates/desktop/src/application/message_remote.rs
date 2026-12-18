use std::{future::Future, pin::Pin, sync::Arc};

use crate::{
    domain::message::{
        ChatMember, ChatMessageSearchPage, ChatTab, ChatUnreadState, Conversation, CreateChatInput,
        Message, SavedMessage,
    },
    domain::message_content::OutgoingBlock,
    domain::search::{
        CommanderSuggestions, GraphFileSearchResult, GraphPersonSearchResult, GraphSearchPage,
    },
    errors::AppError,
};

pub type RemoteFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>;
pub type MessageUploadProgress = Arc<dyn Fn(usize, u64, u64) + Send + Sync + 'static>;

fn unavailable<T: Send + 'static>(operation: &'static str) -> RemoteFuture<'static, T> {
    Box::pin(async move {
        Err(AppError::new(
            "teams_remote_unavailable",
            format!("A operação {operation} ainda não está disponível neste adaptador remoto."),
        ))
    })
}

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
    fn current_user(&self) -> RemoteFuture<'_, RemoteUser> {
        unavailable("current_user")
    }

    fn chat_details(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Conversation> {
        let _ = (chat_id, current_user_id);
        unavailable("chat_details")
    }

    fn list_chats(
        &self,
        current_user_id: String,
        next_link: Option<String>,
    ) -> RemoteFuture<'_, RemoteChatPage> {
        let _ = (current_user_id, next_link);
        unavailable("list_chats")
    }

    fn startup_chat_page(&self, current_user_id: String) -> RemoteFuture<'_, RemoteChatPage> {
        self.list_chats(current_user_id, None)
    }

    fn chat_unread_states(
        &self,
        current_user_id: String,
        chat_ids: Vec<String>,
    ) -> RemoteFuture<'_, Vec<ChatUnreadState>> {
        let _ = (current_user_id, chat_ids);
        unavailable("chat_unread_states")
    }

    fn list_saved_messages(&self) -> RemoteFuture<'_, Vec<SavedMessage>> {
        unavailable("list_saved_messages")
    }

    fn allow_priority_messages(&self) -> RemoteFuture<'_, bool> {
        unavailable("allow_priority_messages")
    }

    fn set_saved_message(
        &self,
        conversation_id: String,
        root_id: String,
        message_id: String,
        saved: bool,
    ) -> RemoteFuture<'_, ()> {
        let _ = (conversation_id, root_id, message_id, saved);
        unavailable("set_saved_message")
    }

    fn search_chat_messages(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<'_, ChatMessageSearchPage> {
        let _ = (query, offset);
        unavailable("search_chat_messages")
    }

    fn search_people(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<'_, GraphSearchPage<GraphPersonSearchResult>> {
        let _ = (query, offset);
        unavailable("search_people")
    }

    fn search_files(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<'_, GraphSearchPage<GraphFileSearchResult>> {
        let _ = (query, offset);
        unavailable("search_files")
    }

    fn commander_suggestions(
        &self,
        query: String,
        session_id: String,
    ) -> RemoteFuture<'_, CommanderSuggestions> {
        let _ = (query, session_id);
        unavailable("commander_suggestions")
    }

    fn search_message_context(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Vec<Message>> {
        let _ = (chat_id, message_id, current_user_id);
        unavailable("search_message_context")
    }

    fn chat_members(&self, chat_id: String) -> RemoteFuture<'_, Vec<ChatMember>> {
        let _ = chat_id;
        unavailable("chat_members")
    }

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

    fn chat_tabs(&self, chat_id: String) -> RemoteFuture<'_, Vec<ChatTab>> {
        let _ = chat_id;
        unavailable("chat_tabs")
    }

    fn add_chat_website_tab(
        &self,
        chat_id: String,
        display_name: String,
        website_url: String,
    ) -> RemoteFuture<'_, ChatTab> {
        let _ = (chat_id, display_name, website_url);
        unavailable("add_chat_website_tab")
    }

    fn delete_chat_tab(&self, chat_id: String, tab_id: String) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, tab_id);
        unavailable("delete_chat_tab")
    }

    fn create_chat(
        &self,
        current_user_id: String,
        input: CreateChatInput,
    ) -> RemoteFuture<'_, Conversation> {
        let _ = (current_user_id, input);
        unavailable("create_chat")
    }

    fn create_echo_test_bot_thread(&self, current_user_id: String) -> RemoteFuture<'_, String> {
        let _ = current_user_id;
        unavailable("create_echo_test_bot_thread")
    }

    fn rename_group_chat(&self, chat_id: String, topic: String) -> RemoteFuture<'_, String> {
        let _ = (chat_id, topic);
        unavailable("rename_group_chat")
    }

    fn remove_group_chat_member(&self, chat_id: String, user_id: String) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, user_id);
        unavailable("remove_group_chat_member")
    }

    fn add_group_chat_member(
        &self,
        chat_id: String,
        user_id: String,
        share_history: bool,
        add_as_guest: bool,
    ) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, user_id, share_history, add_as_guest);
        unavailable("add_group_chat_member")
    }

    fn latest_messages(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage> {
        let _ = (chat_id, current_user_id);
        unavailable("latest_messages")
    }

    fn older_messages(
        &self,
        next_link: String,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage> {
        let _ = (next_link, chat_id, current_user_id);
        unavailable("older_messages")
    }

    fn send_message(&self, chat_id: String, content: String) -> RemoteFuture<'_, Message> {
        let _ = (chat_id, content);
        unavailable("send_message")
    }

    fn send_rich_message(
        &self,
        chat_id: String,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
    ) -> RemoteFuture<'_, Message> {
        let _ = (chat_id, blocks, is_important);
        unavailable("send_rich_message")
    }

    fn send_rich_message_with_upload_progress(
        &self,
        chat_id: String,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
        progress: MessageUploadProgress,
        cancel: tokio::sync::watch::Receiver<bool>,
    ) -> RemoteFuture<'_, Message> {
        let _ = (progress, cancel);
        self.send_rich_message(chat_id, blocks, is_important)
    }

    fn invoke_card_action(
        &self,
        chat_id: String,
        message_id: String,
        bot_id: String,
        name: Option<String>,
        value: serde_json::Value,
        display_name: String,
    ) -> RemoteFuture<'_, serde_json::Value> {
        let _ = (chat_id, message_id, bot_id, name, value, display_name);
        unavailable("invoke_card_action")
    }

    fn mark_chat_unread(
        &self,
        chat_id: String,
        current_user_id: String,
        last_message_read_date_time: Option<String>,
    ) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, current_user_id, last_message_read_date_time);
        unavailable("mark_chat_unread")
    }

    fn set_chat_hidden(
        &self,
        chat_id: String,
        current_user_id: String,
        hidden: bool,
    ) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, current_user_id, hidden);
        unavailable("set_chat_hidden")
    }

    fn clear_chat_history(&self, chat_id: String, cleared_until_ms: i64) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, cleared_until_ms);
        unavailable("clear_chat_history")
    }

    fn set_chat_muted(&self, chat_id: String, muted: bool) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, muted);
        unavailable("set_chat_muted")
    }

    fn chat_muted(&self, chat_id: String) -> RemoteFuture<'_, bool> {
        let _ = chat_id;
        unavailable("chat_muted")
    }

    fn pinned_chat_message_ids(&self, chat_id: String) -> RemoteFuture<'_, Vec<String>> {
        let _ = chat_id;
        unavailable("pinned_chat_message_ids")
    }

    fn set_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, message_id, pinned);
        unavailable("set_chat_message_pinned")
    }

    fn chat_message_by_id(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Message> {
        let _ = (chat_id, message_id, current_user_id);
        unavailable("chat_message_by_id")
    }

    fn change_message_reaction(
        &self,
        chat_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
    ) -> RemoteFuture<'_, ()> {
        let _ = (chat_id, message_id, reaction_type, remove);
        unavailable("change_message_reaction")
    }

    fn edit_message(&self, message: &Message, body: String) -> RemoteFuture<'_, ()> {
        let _ = (message, body);
        unavailable("edit_message")
    }

    fn set_message_important(
        &self,
        message: Message,
        important: bool,
    ) -> RemoteFuture<'_, Message> {
        let _ = (message, important);
        unavailable("set_message_important")
    }

    fn delete_message(
        &self,
        user_id: String,
        chat_id: String,
        message_id: String,
    ) -> RemoteFuture<'_, ()> {
        let _ = (user_id, chat_id, message_id);
        unavailable("delete_message")
    }

    fn restore_message(
        &self,
        user_id: String,
        chat_id: String,
        message_id: String,
    ) -> RemoteFuture<'_, Message> {
        let _ = (user_id, chat_id, message_id);
        unavailable("restore_message")
    }

    fn hosted_image(
        &self,
        chat_id: String,
        message_id: String,
        hosted_id: String,
    ) -> RemoteFuture<'_, Vec<u8>> {
        let _ = (chat_id, message_id, hosted_id);
        unavailable("hosted_image")
    }

    fn teams_image(&self, chat_id: String, url: String) -> RemoteFuture<'_, (Vec<u8>, String)> {
        let _ = (chat_id, url);
        unavailable("teams_image")
    }
}
