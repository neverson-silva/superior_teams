use super::*;

impl StartupData {
    pub(super) async fn list_graph_chats_page(
        &self,
        current_user_id: &str,
    ) -> Result<RemoteChatPage, AppError> {
        let page: ODataPage<GraphChat> = self
            .get_json(
                "/me/chats?$top=50&$expand=members,lastMessagePreview&$orderby=lastMessagePreview/createdDateTime%20desc",
                "Chat.ReadBasic",
            )
            .await?;
        let conversations = page
            .value
            .into_iter()
            .enumerate()
            .filter(|(_, chat)| {
                !chat.chat_type.eq_ignore_ascii_case("oneOnOne")
                    || !is_self_direct_chat(&chat.id, current_user_id)
            })
            .map(|(index, chat)| chat.into_domain(current_user_id, index))
            .collect();
        let next_link = page
            .next_link
            .filter(|link| validate_graph_cursor(link, "/me/chats").is_ok());
        Ok(RemoteChatPage {
            conversations,
            next_link,
            display_user_id: None,
        })
    }

    pub(super) async fn graph_messages_page(
        &self,
        chat_id: &str,
        current_user_id: &str,
    ) -> Result<RemoteMessagePage, AppError> {
        let path = format!(
            "/chats/{}/messages?$top=50&$orderby=createdDateTime%20desc",
            urlencoding_segment(chat_id)
        );
        let page: ODataPage<GraphMessage> = self.get_json(&path, "Chat.Read").await?;
        let messages = page
            .value
            .into_iter()
            .map(|message| message.into_domain(chat_id, current_user_id))
            .collect();
        let route = format!("/chats/{}/messages", urlencoding_segment(chat_id));
        let next_link = page
            .next_link
            .filter(|link| validate_graph_cursor(link, &route).is_ok());
        Ok(RemoteMessagePage {
            messages,
            next_link,
        })
    }

    /// Fetches the authoritative body and attachment fields for one Graph
    /// message. List responses can be sparse for rich content, so this is
    /// called only after a ChatSvc fallback message was matched and its card
    /// attachment is still absent.
    pub(super) async fn graph_message_details(
        &self,
        chat_id: &str,
        message_id: &str,
        current_user_id: &str,
    ) -> Result<Message, AppError> {
        let path = format!(
            "/chats/{}/messages/{}?$select=id,from,body,attachments,createdDateTime,lastModifiedDateTime,deletedDateTime,messageType,importance,mentions,reactions",
            urlencoding_segment(chat_id),
            urlencoding_segment(message_id)
        );
        let message: GraphMessage = self.get_json(&path, "Chat.Read").await?;
        Ok(message.into_domain(chat_id, current_user_id))
    }
}
