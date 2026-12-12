use super::*;
use crate::domain::user::DirectoryPerson;

impl StartupData {
    pub async fn search_directory_people(
        &self,
        query: &str,
    ) -> Result<Vec<DirectoryPerson>, AppError> {
        let query = query.trim();
        if query.chars().count() < 2 || query.chars().count() > 100 {
            return Err(AppError::new(
                "directory_query",
                "Digite entre 2 e 100 caracteres para buscar pessoas.",
            ));
        }
        if query.chars().any(char::is_control) {
            return Err(AppError::new(
                "directory_query",
                "A busca contém caracteres inválidos.",
            ));
        }

        let escaped = query.replace('\\', "\\\\").replace('"', "\\\"");
        let search = format!("\"displayName:{escaped}\" OR \"mail:{escaped}\"");
        let mut url = Url::parse(&format!("{GRAPH_ROOT}/users"))
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.query_pairs_mut()
            .append_pair("$search", &search)
            .append_pair("$count", "true")
            .append_pair("$orderby", "displayName")
            .append_pair("$top", "8")
            .append_pair("$select", "id,displayName,mail,userPrincipalName");

        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "User.ReadBasic.All")
            .await
            .map_err(auth_app_error)?;
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .header("ConsistencyLevel", "eventual")
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "graph_connection",
                    "Não foi possível conectar ao Microsoft Graph.",
                )
            })?;
        let status = response.status();
        self.auth.note_unrecovered_auth_status(status);
        if !status.is_success() {
            let message = response.text().await.unwrap_or_default();
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else if status.as_u16() == 403 {
                    "graph_permission"
                } else {
                    "graph_http"
                },
                format!(
                    "Microsoft Graph respondeu HTTP {}: {}",
                    status.as_u16(),
                    message.chars().take(500).collect::<String>()
                ),
            ));
        }
        let page: ODataPage<GraphDirectoryUser> = response.json().await.map_err(|_| {
            AppError::new(
                "graph_response",
                "A resposta de pesquisa do diretório é inválida.",
            )
        })?;
        Ok(page
            .value
            .into_iter()
            .take(8)
            .map(|user| DirectoryPerson {
                id: user.id,
                display_name: user.display_name,
                mail: user.mail,
                user_principal_name: user.user_principal_name,
            })
            .collect())
    }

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
        let event_participant_ids = page
            .value
            .iter()
            .filter_map(|message| message.event_detail.as_ref())
            .flat_map(graph_event_participant_ids)
            .collect::<Vec<_>>();
        let event_names = if event_participant_ids.is_empty() {
            std::collections::HashMap::new()
        } else {
            self.chat_service_profile_names(event_participant_ids).await
        };
        let messages = page
            .value
            .into_iter()
            .map(|mut message| {
                if let Some(detail) = message.event_detail.as_mut() {
                    enrich_graph_event_names(detail, &event_names);
                }
                message.into_domain(chat_id, current_user_id)
            })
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
