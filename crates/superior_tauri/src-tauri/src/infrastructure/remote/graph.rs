use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

mod calendar;
mod chat_people;
mod chat_service;
mod files;
mod meeting;
mod message_content;
pub(crate) use message_content::recover_attachment_media;
mod presence;
mod search;
mod teams;
pub use calendar::teams_meeting_url;
pub use teams::{sharepoint_file_url, teams_tab_url};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use session::{Method, Request, Scope};
use url::Url;

use crate::{
    application::message_remote::{
        MessageRemote, RemoteChatPage, RemoteFuture, RemoteMessagePage, RemoteUser,
    },
    domain::message::{
        ChatMember, ChatMessageSearchPage, ChatTab, ChatUnreadState, Conversation,
        ConversationParticipant, CreateChatInput, DELETED_MESSAGE_LABEL, Message, MessageReaction,
        reaction_unicode, same_user,
    },
    domain::message_content::{
        MAX_MESSAGE_CONTENT_BYTES, MAX_MESSAGE_IMAGE_BYTES, MessageBlock, MessageContent,
        OutgoingBlock, OutgoingMention,
    },
    domain::user::{ChatUserProfile, CurrentUserProfile, DirectoryPerson},
    errors::AppError,
    infrastructure::security::auth_service::{
        AuthService, map_graph_session_error, map_teams_session_error, network_block_payload_error,
    },
};

const GRAPH_ROOT: &str = "https://graph.microsoft.com/v1.0";
const GRAPH_PAGE_SIZE: usize = 50;
const MAX_CHAT_UNREAD_PAGES: usize = 10;
const MAX_CHAT_TAB_PAGES: usize = 20;
const MAX_CHAT_MEMBER_PAGES: usize = 20;
const MAX_PINNED_CHAT_MESSAGE_PAGES: usize = 20;
const WEBSITE_TAB_APP_ID: &str = "com.microsoft.teamspace.tab.web";
const GRAPH_CHAT_NEXT_PREFIX: &str = "graph-chat:next:";
const GRAPH_MESSAGE_NEXT_PREFIX: &str = "graph-message:next:";
const DIRECTORY_SEARCH_SCOPE: &str = "User.ReadBasic.All";
const DIRECTORY_SEARCH_LIMIT: usize = 8;

fn chat_read_scope_unavailable(error: &AppError) -> bool {
    matches!(
        error.code.as_str(),
        "graph_forbidden" | "graph_scope_unavailable"
    )
}

#[derive(Clone)]
pub struct GraphClient {
    auth: Arc<AuthService>,
    chat_service: chat_service::ChatServiceClient,
}

impl GraphClient {
    pub fn new(auth: Arc<AuthService>) -> Self {
        Self {
            chat_service: chat_service::ChatServiceClient::new(auth.clone()),
            auth,
        }
    }

    pub async fn chat_notification_preferences(
        &self,
    ) -> Result<ChatNotificationPreferences, AppError> {
        let session = self.auth.session().await?;
        let document = chatsvc::ChatSettingsClient::new(&session)
            .read()
            .await
            .map_err(|error| AppError::new("notification_preferences", error.to_string()))?;
        let settings = document.settings().notifications;
        Ok(ChatNotificationPreferences {
            chat_messages_banner: settings.chat_messages.shows_banner(),
            personal_mentions_banner: settings.personal_mentions.shows_banner(),
            everyone_mentions_banner: settings.everyone_mentions.shows_banner(),
            show_preview: settings.show_preview,
        })
    }

    pub async fn chat_notification_delivery_settings(
        &self,
        chat_id: &str,
    ) -> Result<ChatNotificationDeliverySettings, AppError> {
        let session = self.auth.session().await?;
        let thread = chatsvc::ChatListing::new(&session)
            .thread(chat_id)
            .await
            .map_err(|error| match error {
                chatsvc::Error::Session(error) => map_teams_session_error(error),
                _ => AppError::new(
                    "teams_chat_settings",
                    "Não foi possível consultar as notificações da conversa.",
                ),
            })?;
        if let Some(error) = network_block_payload_error(&thread) {
            return Err(error);
        }
        Ok(parse_chat_notification_delivery_settings(&thread))
    }

    async fn ensure_website_tab_app_installed(&self, chat_id: &str) -> Result<bool, AppError> {
        let resource = ["chats", chat_id, "installedApps"];
        let mut url = Url::parse(&graph_url(&resource)?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.query_pairs_mut()
            .append_pair("$expand", "teamsAppDefinition");
        let mut next_url = Some(url.to_string());
        let mut visited = HashSet::new();
        while let Some(page_url) = next_url {
            if !visited.insert(page_url.clone()) {
                return Err(AppError::new(
                    "graph_cursor",
                    "A paginação dos apps instalados nesta conversa é inválida.",
                ));
            }
            if visited.len() > MAX_CHAT_TAB_PAGES {
                return Err(AppError::new(
                    "chat_apps_page_limit",
                    "A conversa possui mais páginas de apps do que o limite de leitura desta ação.",
                ));
            }
            if visited.len() > 1 {
                validate_graph_collection_cursor(&page_url, &resource)?;
            }
            let page: ODataPage<GraphChatInstalledApp> = self
                .request_json(Request::get(page_url), "TeamsAppInstallation.ReadForChat")
                .await?;
            if page.value.iter().any(|app| {
                app.teams_app_definition
                    .as_ref()
                    .and_then(|definition| definition.teams_app_id.as_deref())
                    == Some(WEBSITE_TAB_APP_ID)
            }) {
                return Ok(false);
            }
            next_url = page.next_link;
        }

        let install_url = graph_url(&["chats", chat_id, "installedApps"])?;
        let app_binding = graph_url(&["appCatalogs", "teamsApps", WEBSITE_TAB_APP_ID])?;
        let mut request = Request::with_body(
            Method::Post,
            install_url,
            json!({ "teamsApp@odata.bind": app_binding }),
        );
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        let response = self
            .request(request, "TeamsAppInstallation.ReadWriteForChat")
            .await?;
        if response.status != 201 {
            return Err(AppError::new(
                "chat_website_app_install",
                "O Graph não confirmou a instalação do app Website nesta conversa.",
            ));
        }
        Ok(true)
    }

    async fn get_json<T: DeserializeOwned>(&self, url: &str, scope: &str) -> Result<T, AppError> {
        validate_graph_url(url)?;
        let mut request = Request::get(url.to_string());
        request.headers.push((
            "Prefer".to_string(),
            "outlook.body-content-type=\"text\"".to_string(),
        ));
        self.request_json(request, scope).await
    }

    async fn request_json<T: DeserializeOwned>(
        &self,
        request: Request,
        scope: &str,
    ) -> Result<T, AppError> {
        let response = self.request(request, scope).await?;
        serde_json::from_value::<T>(response.body).map_err(|_| {
            AppError::new(
                "graph_response",
                "O Microsoft Graph retornou uma resposta inválida.",
            )
        })
    }

    async fn get_message_json<T: DeserializeOwned>(
        &self,
        url: &str,
        scope: &str,
    ) -> Result<T, AppError> {
        validate_graph_url(url)?;
        self.request_json(Request::get(url.to_string()), scope)
            .await
    }

    async fn request(
        &self,
        request: Request,
        scope: &str,
    ) -> Result<session::ApiResponse, AppError> {
        validate_graph_url(&request.url)?;
        let request_url = request.url.clone();
        let response = self
            .auth
            .session()
            .await?
            .send(request, &Scope::graph(scope.to_string()))
            .await
            .map_err(|error| map_graph_session_error(error, scope))?;
        if let Some(error) = network_block_payload_error(&response.body) {
            return Err(error);
        }
        if !(200..300).contains(&response.status) {
            return Err(map_graph_session_error(
                session::Error::api(response.status, &request_url, response.body),
                scope,
            ));
        }
        Ok(response)
    }

    async fn mutate_message(&self, request: Request) -> Result<(), AppError> {
        let response = self.request(request, "Chat.ReadWrite").await?;
        if response.status != 204 {
            return Err(AppError::new(
                "graph_response",
                "O Graph não confirmou a alteração.",
            ));
        }
        Ok(())
    }

    pub async fn current_user_profile(&self) -> Result<CurrentUserProfile, AppError> {
        let user: GraphUser = self
            .get_json(
                &format!("{GRAPH_ROOT}/me?$select=id,displayName,mail,userPrincipalName"),
                "User.Read",
            )
            .await?;
        Ok(CurrentUserProfile {
            id: user.id,
            display_name: user.display_name,
            mail: user.mail,
            user_principal_name: user.user_principal_name,
        })
    }

    /// Resolve the account profile through the Teams session when Graph `/me`
    /// is unavailable to this browser session. The Teams client already uses
    /// this endpoint for participant names, so this keeps identity independent
    /// of the optional Graph `User.Read` grant.
    pub async fn teams_user_profile(&self, user_id: &str) -> Result<CurrentUserProfile, AppError> {
        let profile = self.fetch_teams_user_profile(user_id).await?;
        Ok(CurrentUserProfile {
            id: profile.user_id,
            display_name: profile.display_name,
            mail: profile.email,
            user_principal_name: profile.user_principal_name,
        })
    }

    pub async fn chat_user_profile(&self, user_id: &str) -> Result<ChatUserProfile, AppError> {
        let profile = self.fetch_teams_user_profile(user_id).await?;
        Ok(ChatUserProfile {
            id: profile.user_id,
            display_name: profile.display_name,
            mail: profile.email,
            user_principal_name: profile.user_principal_name,
            job_title: profile.job_title,
            department: profile.department,
        })
    }

    pub async fn chat_user_org_chart(
        &self,
        user_id: &str,
    ) -> Result<crate::domain::user::ChatUserOrgChart, AppError> {
        if uuid::Uuid::parse_str(user_id).is_err() {
            return Err(AppError::new(
                "account_identity_missing",
                "O identificador do usuário é inválido.",
            ));
        }
        let manager_url =
            format!("{GRAPH_ROOT}/users/{user_id}/manager?$select=id,displayName,jobTitle");
        let reports_url =
            format!("{GRAPH_ROOT}/users/{user_id}/directReports?$select=id,displayName,jobTitle");
        validate_graph_url(&manager_url)?;
        validate_graph_url(&reports_url)?;
        let requests = [
            Request::get(manager_url.clone()),
            Request::get(reports_url.clone()),
        ];
        let mut responses = self
            .auth
            .session()
            .await?
            .batch(&requests, &Scope::graph("User.ReadBasic.All"))
            .await
            .map_err(|error| map_graph_session_error(error, "User.ReadBasic.All"))?
            .into_iter();
        let manager = responses.next().ok_or_else(|| {
            AppError::new(
                "graph_response",
                "O Microsoft Graph não retornou o organograma.",
            )
        })?;
        let reports = responses.next().ok_or_else(|| {
            AppError::new(
                "graph_response",
                "O Microsoft Graph não retornou o organograma.",
            )
        })?;
        if manager.status != 404 && !manager.is_success() {
            return Err(map_graph_session_error(
                session::Error::api(manager.status, &manager_url, manager.body),
                "User.ReadBasic.All",
            ));
        }
        if !reports.is_success() {
            return Err(map_graph_session_error(
                session::Error::api(reports.status, &reports_url, reports.body),
                "User.ReadBasic.All",
            ));
        }
        let manager = manager
            .is_success()
            .then(|| serde_json::from_value(manager.body).ok())
            .flatten();
        let direct_reports = reports
            .body
            .get("value")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        Ok(crate::domain::user::ChatUserOrgChart {
            manager,
            direct_reports,
        })
    }

    async fn fetch_teams_user_profile(
        &self,
        user_id: &str,
    ) -> Result<chatsvc::UserProfile, AppError> {
        if uuid::Uuid::parse_str(user_id).is_err() {
            return Err(AppError::new(
                "account_identity_missing",
                "O identificador do usuário é inválido.",
            ));
        }
        let session = self.auth.session().await?;
        let mut profiles = chatsvc::UserProfiles::new(&session)
            .fetch(&[user_id.to_owned()])
            .await
            .map_err(|_| {
                AppError::new(
                    "teams_profile_unavailable",
                    "Não foi possível carregar as informações do perfil pelo Teams.",
                )
            })?;
        profiles
            .drain(..)
            .find(|profile| profile.user_id.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| {
                AppError::new(
                    "teams_profile_unavailable",
                    "O Teams não retornou as informações desse perfil.",
                )
            })
    }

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

        let url = directory_search_url(query)?;
        let mut request = Request::get(url);
        request
            .headers
            .push(("ConsistencyLevel".to_string(), "eventual".to_string()));
        let response: ODataPage<GraphUser> =
            self.request_json(request, DIRECTORY_SEARCH_SCOPE).await?;
        Ok(response
            .value
            .into_iter()
            .take(DIRECTORY_SEARCH_LIMIT)
            .map(|user| DirectoryPerson {
                id: user.id,
                display_name: user.display_name,
                mail: user.mail,
                user_principal_name: user.user_principal_name,
            })
            .collect())
    }

    async fn get_current_user(&self) -> Result<CurrentUserProfile, AppError> {
        self.current_user_profile().await
    }

    async fn list_chats_page(
        &self,
        current_user_id: &str,
        next_link: Option<&str>,
    ) -> Result<RemoteChatPage, AppError> {
        match self.list_chats_page_once(current_user_id, next_link).await {
            Err(error) if error.code == "teams_chat_cursor" && next_link.is_some() => {
                // A cursor is only a pagination hint. If a provider rejects an
                // otherwise saved cursor, restart from the first page instead of
                // turning a stale list position into a sign-in or sync failure.
                self.first_chats_page(current_user_id).await
            }
            result => result,
        }
    }

    async fn list_chats_page_once(
        &self,
        current_user_id: &str,
        next_link: Option<&str>,
    ) -> Result<RemoteChatPage, AppError> {
        if let Some(next_link) = next_link {
            if let Some(graph_cursor) = next_link.strip_prefix(GRAPH_CHAT_NEXT_PREFIX) {
                return if validate_graph_chat_cursor(graph_cursor, current_user_id).is_ok() {
                    self.list_graph_chats_page(current_user_id, Some(graph_cursor))
                        .await
                } else {
                    self.first_chats_page(current_user_id).await
                };
            }
            if let Some(chat_service_cursor) =
                next_link.strip_prefix(chat_service::CHAT_LIST_CURSOR_PREFIX)
            {
                return self
                    .chat_service
                    .list_chats_page(current_user_id, Some(chat_service_cursor))
                    .await;
            }
            // Older app instances kept provider cursors without a tag. Detect
            // their owning API before making a request so a Graph nextLink is
            // never sent to ChatSvc just because its URL is unfamiliar.
            if validate_graph_chat_cursor(next_link, current_user_id).is_ok() {
                return self
                    .list_graph_chats_page(current_user_id, Some(next_link))
                    .await;
            }
            // Legacy or expired cursors are local pagination state, not an auth
            // failure. Older versions persisted untagged private cursors, so
            // discard those and rebuild the first page through the current route.
            return self.first_chats_page(current_user_id).await;
        }

        self.first_chats_page(current_user_id).await
    }

    async fn first_chats_page(&self, current_user_id: &str) -> Result<RemoteChatPage, AppError> {
        match self
            .chat_service
            .list_chats_page(current_user_id, None)
            .await
        {
            Ok(page) if !page.conversations.is_empty() => Ok(page),
            Ok(chat_service_page) => {
                match self.list_graph_chats_page(current_user_id, None).await {
                    Ok(graph_page) if !graph_page.conversations.is_empty() => Ok(graph_page),
                    Err(graph_error) => {
                        // ChatSvc may have returned an empty page, but a denied
                        // or failed Graph fallback means we cannot distinguish an
                        // actually empty account from a list that could not be read.
                        // Preserve the concrete failure for the UI instead of
                        // silently reporting that there are no conversations.
                        Err(graph_error)
                    }
                    Ok(_) => Ok(chat_service_page),
                }
            }
            Err(chat_service_error) => {
                if matches!(
                    chat_service_error.code.as_str(),
                    "auth_required" | "teams_scope_unavailable"
                ) {
                    return Err(chat_service_error);
                }
                match self.list_graph_chats_page(current_user_id, None).await {
                    Ok(graph_page) if !graph_page.conversations.is_empty() => Ok(graph_page),
                    Ok(_) if chat_service_error.code == "teams_chat_cursor" => Err(AppError::new(
                        "teams_chat_list_unavailable",
                        "Não foi possível carregar a lista de conversas. Confira o status da sessão no app e tente sincronizar novamente.",
                    )),
                    Err(graph_error)
                        if chat_service_error.code == "connection_lost"
                            && graph_error.code != "auth_required" =>
                    {
                        // A denied Graph fallback must not disguise a proxy or
                        // network failure from the Teams conversation service.
                        Err(chat_service_error)
                    }
                    Err(graph_error)
                        if matches!(
                            graph_error.code.as_str(),
                            "auth_required" | "graph_scope_unavailable" | "graph_forbidden"
                        ) =>
                    {
                        Err(graph_error)
                    }
                    Err(_) if chat_service_error.code == "teams_chat_cursor" => Err(AppError::new(
                        "teams_chat_list_unavailable",
                        "Não foi possível carregar a lista de conversas. Confira o status da sessão no app e tente sincronizar novamente.",
                    )),
                    _ => Err(chat_service_error),
                }
            }
        }
    }

    async fn list_graph_chats_page(
        &self,
        current_user_id: &str,
        next_link: Option<&str>,
    ) -> Result<RemoteChatPage, AppError> {
        let url = match next_link {
            Some(next_link) => {
                validate_graph_chat_cursor(next_link, current_user_id)?;
                next_link.to_owned()
            }
            None => graph_chat_list_url()?,
        };
        let page: ODataPage<GraphChat> = self.get_json(&url, "Chat.ReadBasic").await?;
        let display_user_id =
            chat_people::display_user_from_chats(page.value.iter().map(|chat| chat.id.as_str()));
        let current_user_id = display_user_id.as_deref().unwrap_or(current_user_id);
        let conversations = page
            .value
            .into_iter()
            .map(|chat| chat.into_conversation(current_user_id))
            .collect::<Vec<_>>();
        let next_link = page
            .next_link
            .filter(|link| {
                !conversations.is_empty()
                    && validate_graph_chat_cursor(link, current_user_id).is_ok()
            })
            .map(|link| format!("{GRAPH_CHAT_NEXT_PREFIX}{link}"));
        Ok(RemoteChatPage {
            conversations,
            next_link,
            display_user_id,
        })
    }

    async fn list_graph_chat_unread_states(
        &self,
        current_user_id: &str,
        chat_ids: &[String],
    ) -> Result<Vec<ChatUnreadState>, AppError> {
        let mut remaining = chat_ids.iter().cloned().collect::<HashSet<_>>();
        let mut next_link = None;
        let mut unread_states = Vec::with_capacity(chat_ids.len());

        for _ in 0..MAX_CHAT_UNREAD_PAGES {
            let url = match next_link.as_deref() {
                Some(next_link) => {
                    validate_graph_chat_cursor(next_link, current_user_id)?;
                    next_link.to_owned()
                }
                None => graph_chat_unread_list_url()?,
            };
            let page: ODataPage<GraphChat> = self.get_json(&url, "Chat.ReadBasic").await?;
            for chat in page.value {
                if remaining.remove(&chat.id) {
                    let is_unread = chat.unread_state(current_user_id);
                    unread_states.push(ChatUnreadState {
                        chat_id: chat.id,
                        is_unread,
                    });
                }
            }
            if remaining.is_empty() {
                break;
            }
            let Some(link) = page.next_link else {
                break;
            };
            if validate_graph_chat_cursor(&link, current_user_id).is_err() {
                break;
            }
            next_link = Some(link);
        }

        Ok(unread_states)
    }

    async fn latest_messages_page(
        &self,
        chat_id: &str,
        current_user_id: &str,
    ) -> Result<RemoteMessagePage, AppError> {
        match self
            .chat_service
            .latest_messages_page(chat_id, current_user_id)
            .await
        {
            Ok(mut chat_service_page) => {
                // ChatSvc can return a short page without a backward cursor for
                // conversations whose history is still available through the
                // documented Graph messages collection. In that case use Graph
                // as a bounded recovery page; ChatSvc remains authoritative for
                // records it already returned.
                if chat_service_page.messages.len() >= GRAPH_PAGE_SIZE
                    || chat_service_page.next_link.is_some()
                {
                    self.enrich_chat_service_event_names(&mut chat_service_page.messages)
                        .await;
                    return Ok(chat_service_page);
                }

                match self
                    .list_graph_messages_page(chat_id, current_user_id, None)
                    .await
                {
                    Ok(mut graph_page) if !graph_page.messages.is_empty() => {
                        let mut seen_ids = chat_service_page
                            .messages
                            .iter()
                            .map(|message| message.id.clone())
                            .collect::<HashSet<_>>();
                        chat_service_page.messages.extend(
                            graph_page
                                .messages
                                .drain(..)
                                .filter(|message| seen_ids.insert(message.id.clone())),
                        );
                        chat_service_page.next_link =
                            graph_page.next_link.or(chat_service_page.next_link);
                        self.enrich_chat_service_event_names(&mut chat_service_page.messages)
                            .await;
                        Ok(chat_service_page)
                    }
                    // Empty conversations are valid. A missing optional Graph
                    // grant or transient Graph failure must not discard the
                    // usable ChatSvc result.
                    _ => {
                        self.enrich_chat_service_event_names(&mut chat_service_page.messages)
                            .await;
                        Ok(chat_service_page)
                    }
                }
            }
            Err(chat_service_error) => match self
                .list_graph_messages_page(chat_id, current_user_id, None)
                .await
            {
                Ok(graph_page) => Ok(graph_page),
                Err(graph_error)
                    if graph_error.code == "auth_required"
                        && chat_service_error.code != "connection_lost" =>
                {
                    Err(graph_error)
                }
                // Preserve the failure from the primary provider. A missing
                // optional Graph grant must not hide a ChatSvc status or parse
                // error and make an unsupported route look like a consent issue.
                Err(_) => Err(chat_service_error),
            },
        }
    }

    async fn list_graph_messages_page(
        &self,
        chat_id: &str,
        current_user_id: &str,
        next_link: Option<&str>,
    ) -> Result<RemoteMessagePage, AppError> {
        let url = match next_link {
            Some(next_link) => {
                validate_graph_message_cursor(next_link, chat_id)?;
                next_link.to_owned()
            }
            None => {
                let mut url = Url::parse(&chat_messages_url(chat_id)?)
                    .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                url.query_pairs_mut()
                    .append_pair("$top", &GRAPH_PAGE_SIZE.to_string())
                    .append_pair("$orderby", "createdDateTime desc");
                url.to_string()
            }
        };
        let page: ODataPage<GraphMessage> = self.get_message_json(&url, "Chat.Read").await?;
        let event_participant_ids = page
            .value
            .iter()
            .filter_map(|message| message.event_detail.as_ref())
            .flat_map(|detail| {
                let mut ids = detail
                    .pointer("/initiator/user/id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .into_iter()
                    .collect::<Vec<_>>();
                ids.extend(
                    detail
                        .get("members")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|member| {
                            member
                                .get("id")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned)
                        }),
                );
                ids
            })
            .collect();
        let event_names = self
            .resolve_event_participant_names(event_participant_ids)
            .await;
        let messages = page
            .value
            .into_iter()
            .filter(|message| {
                message
                    .created_date_time
                    .as_deref()
                    .is_some_and(|value| chrono::DateTime::parse_from_rfc3339(value).is_ok())
            })
            .map(|mut message| {
                if let Some(detail) = message.event_detail.as_mut() {
                    enrich_graph_event_names(detail, &event_names);
                }
                message.into_domain(chat_id, current_user_id)
            })
            .collect::<Vec<_>>();
        let next_link = page
            .next_link
            .filter(|link| validate_graph_message_cursor(link, chat_id).is_ok())
            .map(|link| format!("{GRAPH_MESSAGE_NEXT_PREFIX}{link}"));
        Ok(RemoteMessagePage {
            messages,
            next_link,
        })
    }

    async fn enrich_chat_service_event_names(&self, messages: &mut [Message]) {
        let ids = messages
            .iter()
            .filter_map(|message| message.content.meeting_event.as_ref())
            .filter_map(|event| event.get("detail"))
            .flat_map(|detail| {
                let mut ids = detail
                    .pointer("/initiator/user/id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .into_iter()
                    .collect::<Vec<_>>();
                ids.extend(
                    detail
                        .get("members")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|member| {
                            member
                                .get("id")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned)
                        }),
                );
                ids
            })
            .collect();
        let names = self.resolve_event_participant_names(ids).await;
        for message in messages {
            let Some(detail) = message
                .content
                .meeting_event
                .as_mut()
                .and_then(|event| event.get_mut("detail"))
            else {
                continue;
            };
            enrich_graph_event_names(detail, &names);
            let Some(event_type) = detail
                .get("@odata.type")
                .and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            if !matches!(
                event_type,
                "#microsoft.graph.membersAddedEventMessageDetail"
                    | "#microsoft.graph.membersDeletedEventMessageDetail"
                    | "#microsoft.graph.membersLeftEventMessageDetail"
            ) {
                continue;
            }
            let people: Vec<String> = detail
                .get("members")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|member| {
                    member
                        .get("displayName")
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                })
                .collect();
            if people.is_empty() {
                continue;
            }
            let target = graph_system_event_people(&people);
            if message.body.contains("um participante") {
                message.body = message.body.replace("um participante", &target);
            } else if message.body.contains("participantes") {
                message.body = message.body.replace("participantes", &target);
            }
        }
    }

    async fn resolve_event_participant_names(&self, ids: Vec<String>) -> HashMap<String, String> {
        let mut names = self.chat_service.participant_names(ids.clone()).await;
        let mut missing: Vec<String> = ids
            .iter()
            .map(|id| graph_normalize_event_user_id(id))
            .filter(|id| uuid::Uuid::parse_str(id).is_ok() && !names.contains_key(id))
            .collect();
        missing.sort_unstable();
        missing.dedup();

        for chunk in missing.chunks(20) {
            let requests: Vec<_> = chunk
                .iter()
                .enumerate()
                .map(|(index, id)| {
                    json!({
                        "id": index.to_string(),
                        "method": "GET",
                        "url": format!("/users/{id}?$select=id,displayName"),
                    })
                })
                .collect();
            if requests.is_empty() {
                continue;
            }
            let mut request = Request::with_body(
                Method::Post,
                format!("{GRAPH_ROOT}/$batch"),
                json!({ "requests": requests }),
            );
            request
                .headers
                .push(("Content-Type".to_owned(), "application/json".to_owned()));
            let Ok(response) = self
                .request_json::<serde_json::Value>(request, DIRECTORY_SEARCH_SCOPE)
                .await
            else {
                continue;
            };
            for item in response
                .get("responses")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                if item.get("status").and_then(serde_json::Value::as_u64) != Some(200) {
                    continue;
                }
                let Some(body) = item.get("body") else {
                    continue;
                };
                let Some(id) = body
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .map(graph_normalize_event_user_id)
                else {
                    continue;
                };
                let Some(name) = body
                    .get("displayName")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                names.insert(id, name.to_owned());
            }
        }
        names
    }

    async fn list_chat_members(&self, chat_id: &str) -> Result<Vec<ChatMember>, AppError> {
        let url = chat_members_url(chat_id)?;
        let response: ODataPage<GraphChatMember> = self.get_json(&url, "Chat.ReadBasic").await?;
        Ok(response
            .value
            .into_iter()
            .map(|member| ChatMember {
                id: member.id,
                user_id: member.user_id,
                display_name: member.display_name,
                email: member.email,
                roles: member.roles,
            })
            .collect())
    }

    async fn remove_graph_chat_member(&self, chat_id: &str, user_id: &str) -> Result<(), AppError> {
        let member = self
            .find_graph_chat_member(chat_id, user_id)
            .await?
            .ok_or_else(|| {
                AppError::new(
                    "chat_member_not_found",
                    "O Graph não encontrou essa pessoa entre os participantes do grupo.",
                )
            })?;
        let membership_id = member
            .id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "chat_member_not_found",
                    "O Graph não retornou o ID de associação desta pessoa.",
                )
            })?;
        let url = graph_url(&["chats", chat_id, "members", &membership_id])?;
        let response = self
            .request(
                Request {
                    method: Method::Delete,
                    ..Request::get(url)
                },
                "ChatMember.ReadWrite",
            )
            .await?;
        if response.status != 204 {
            return Err(AppError::new(
                "graph_response",
                "O Graph não confirmou a remoção do participante.",
            ));
        }
        Ok(())
    }

    async fn add_graph_chat_member(
        &self,
        chat_id: &str,
        user_id: &str,
        share_history: bool,
        add_as_guest: bool,
    ) -> Result<(), AppError> {
        if self
            .find_graph_chat_member(chat_id, user_id)
            .await?
            .is_some()
        {
            return Err(AppError::new(
                "chat_member_already_exists",
                "Essa pessoa já participa do grupo.",
            ));
        }
        let user_binding = user_binding_url(user_id)?;
        let url = graph_url(&["chats", chat_id, "members"])?;
        let mut body = json!({
            "@odata.type": "#microsoft.graph.aadUserConversationMember",
            "roles": [if add_as_guest { "guest" } else { "owner" }],
            "user@odata.bind": user_binding
        });
        if share_history {
            body["visibleHistoryStartDateTime"] = json!("0001-01-01T00:00:00Z");
        }
        let mut request = Request::with_body(Method::Post, url, body);
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        let response = self.request(request, "ChatMember.ReadWrite").await?;
        if response.status != 201 {
            return Err(AppError::new(
                "graph_response",
                "O Graph não confirmou a inclusão do participante.",
            ));
        }
        Ok(())
    }

    async fn find_graph_chat_member(
        &self,
        chat_id: &str,
        user_id: &str,
    ) -> Result<Option<GraphChatMember>, AppError> {
        let base_url = chat_members_url(chat_id)?;
        let member_route = Url::parse(&base_url)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
            .path()
            .to_string();
        let mut next_link = Some(base_url);
        let mut visited = HashSet::new();
        while let Some(url) = next_link {
            validate_graph_url(&url)?;
            let parsed = Url::parse(&url).map_err(|_| {
                AppError::new("graph_cursor", "O cursor de participantes está inválido.")
            })?;
            if parsed.path() != member_route || !visited.insert(url.clone()) || visited.len() > 20 {
                return Err(AppError::new(
                    "graph_cursor",
                    "A paginação de participantes não pertence a este chat.",
                ));
            }
            let page: ODataPage<GraphChatMember> = self.get_json(&url, "Chat.ReadBasic").await?;
            if let Some(member) = page.value.into_iter().find(|member| {
                member
                    .user_id
                    .as_deref()
                    .is_some_and(|id| same_user(id, user_id))
            }) {
                return Ok(Some(member));
            }
            next_link = page.next_link;
        }
        Ok(None)
    }

    async fn chat_member_tenant_id(
        &self,
        chat_id: &str,
        current_user_id: &str,
    ) -> Result<String, AppError> {
        let members_url = chat_members_url(chat_id)?;
        let member_route = Url::parse(&members_url)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
            .path()
            .to_string();
        let mut next_link = Some(members_url);
        let mut visited = HashSet::new();

        while let Some(url) = next_link {
            validate_graph_url(&url)?;
            if Url::parse(&url)
                .map_err(|_| AppError::new("graph_cursor", "O cursor de paginação está inválido."))?
                .path()
                != member_route
                || !visited.insert(url.clone())
                || visited.len() > 10
            {
                return Err(AppError::new(
                    "graph_cursor",
                    "A paginação dos participantes da conversa é inválida.",
                ));
            }
            let page: ODataPage<GraphChatMember> = self.get_json(&url, "Chat.ReadBasic").await?;
            if let Some(tenant_id) = page
                .value
                .iter()
                .find(|member| {
                    member
                        .user_id
                        .as_deref()
                        .is_some_and(|id| same_user(id, current_user_id))
                })
                .and_then(|member| member.tenant_id.clone())
            {
                return Ok(tenant_id);
            }
            next_link = page.next_link;
        }

        Err(AppError::new(
            "chat_user_identity_missing",
            "Não foi possível identificar sua conta entre os participantes desta conversa.",
        ))
    }

    async fn mark_graph_chat_unread(
        &self,
        chat_id: &str,
        current_user_id: &str,
        last_message_read_date_time: Option<&str>,
    ) -> Result<(), AppError> {
        let tenant_id = self.chat_member_tenant_id(chat_id, current_user_id).await?;
        let url = graph_url(&["chats", chat_id, "markChatUnreadForUser"])?;
        let mut payload = serde_json::json!({
            "user": { "id": current_user_id, "tenantId": tenant_id }
        });
        if let Some(timestamp) = last_message_read_date_time {
            payload["lastMessageReadDateTime"] = serde_json::Value::String(timestamp.to_string());
        }
        let mut request = Request::with_body(Method::Post, url, payload);
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        self.mutate_message(request).await
    }

    async fn set_graph_chat_hidden(
        &self,
        chat_id: &str,
        current_user_id: &str,
        hidden: bool,
    ) -> Result<(), AppError> {
        let tenant_id = self.chat_member_tenant_id(chat_id, current_user_id).await?;
        let action = if hidden {
            "hideForUser"
        } else {
            "unhideForUser"
        };
        let url = graph_url(&["chats", chat_id, action])?;
        let payload = serde_json::json!({
            "user": { "id": current_user_id, "tenantId": tenant_id }
        });
        let mut request = Request::with_body(Method::Post, url, payload);
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        self.mutate_message(request).await
    }

    async fn list_graph_pinned_chat_message_ids(
        &self,
        chat_id: &str,
    ) -> Result<Vec<String>, AppError> {
        let resource = ["chats", chat_id, "pinnedMessages"];
        let mut next_url = Some(graph_url(&resource)?);
        let mut visited = HashSet::new();
        let mut ids = Vec::new();
        while let Some(page_url) = next_url.take() {
            if !visited.insert(page_url.clone()) {
                return Err(AppError::new(
                    "graph_cursor",
                    "O Graph repetiu uma página de mensagens fixadas.",
                ));
            }
            if visited.len() > MAX_PINNED_CHAT_MESSAGE_PAGES {
                return Err(AppError::new(
                    "pinned_messages_page_limit",
                    "A conversa possui mais páginas de mensagens fixadas do que o limite de leitura desta ação.",
                ));
            }
            if visited.len() > 1 {
                validate_graph_collection_cursor(&page_url, &resource)?;
            }
            let page: ODataPage<GraphPinnedChatMessageInfo> =
                self.get_json(&page_url, "Chat.Read").await?;
            ids.extend(page.value.into_iter().filter_map(|item| {
                let id = item.id.trim();
                (!id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control))
                    .then(|| id.to_owned())
            }));
            next_url = page.next_link;
        }
        let mut seen = HashSet::with_capacity(ids.len());
        ids.retain(|id| seen.insert(id.clone()));
        Ok(ids)
    }

    async fn set_graph_chat_message_pinned(
        &self,
        chat_id: &str,
        message_id: &str,
        pinned: bool,
    ) -> Result<(), AppError> {
        let url = if pinned {
            graph_url(&["chats", chat_id, "pinnedMessages"])?
        } else {
            graph_url(&["chats", chat_id, "pinnedMessages", message_id])?
        };
        let request = if pinned {
            let message_url = graph_url(&["chats", chat_id, "messages", message_id])?;
            let mut request = Request::with_body(
                Method::Post,
                url,
                json!({ "message@odata.bind": message_url }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            request
        } else {
            Request {
                method: Method::Delete,
                ..Request::get(url)
            }
        };
        let response = self
            .request(
                request,
                if pinned {
                    "ChatMessage.Send"
                } else {
                    "Chat.ReadWrite"
                },
            )
            .await?;
        let expected_status = if pinned { 201 } else { 204 };
        if response.status != expected_status {
            return Err(AppError::new(
                "graph_response",
                "O Graph não confirmou a alteração da mensagem fixada.",
            ));
        }
        if pinned {
            let created: GraphPinnedChatMessageInfo = serde_json::from_value(response.body)
                .map_err(|_| {
                    AppError::new(
                        "graph_response",
                        "O Graph confirmou a fixação sem retornar o identificador esperado.",
                    )
                })?;
            if created.id != message_id {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph retornou outra mensagem após a fixação.",
                ));
            }
        }
        Ok(())
    }

    pub(crate) async fn chat_service_message_for_media_repair(
        &self,
        chat_id: &str,
        message_id: &str,
        current_user_id: &str,
    ) -> Result<Option<Message>, AppError> {
        self.chat_service
            .message_for_media_repair(chat_id, message_id, current_user_id)
            .await
    }

    async fn get_graph_chat_message_by_id(
        &self,
        chat_id: &str,
        message_id: &str,
        current_user_id: &str,
    ) -> Result<Message, AppError> {
        let url = graph_url(&["chats", chat_id, "messages", message_id])?;
        let message: GraphMessage = self.get_message_json(&url, "Chat.Read").await?;
        if message.id != message_id {
            return Err(AppError::new(
                "graph_message_mismatch",
                "O Graph retornou outra mensagem para esta fixação.",
            ));
        }
        Ok(message.into_domain(chat_id, current_user_id))
    }

    async fn create_graph_chat(
        &self,
        current_user_id: &str,
        input: CreateChatInput,
    ) -> Result<Conversation, AppError> {
        let recipient_count = input.recipients.len() + input.guest_recipients.len();
        let is_group = recipient_count > 1;
        let chat_type = if is_group { "group" } else { "oneOnOne" };
        let mut members = Vec::with_capacity(recipient_count + 1);
        members.push(create_chat_member(
            user_binding_url(current_user_id)?,
            "owner",
        ));
        for recipient in &input.recipients {
            members.push(create_chat_member(user_binding_url(recipient)?, "owner"));
        }
        for recipient in &input.guest_recipients {
            members.push(create_chat_member(user_binding_url(recipient)?, "guest"));
        }
        let payload = CreateGraphChatRequest {
            chat_type,
            topic: input.topic.clone(),
            members,
        };
        let mut request = Request::with_body(
            Method::Post,
            format!("{GRAPH_ROOT}/chats"),
            serde_json::to_value(payload).map_err(|_| {
                AppError::new("graph_request", "A conversa não pôde ser preparada.")
            })?,
        );
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        let created: GraphChat = self.request_json(request, "Chat.Create").await?;

        let mut participants: Vec<_> = created
            .members
            .into_iter()
            .filter_map(|member| {
                Some(ConversationParticipant {
                    user_id: member.user_id?,
                    display_name: member.display_name,
                })
            })
            .collect();
        if participants.is_empty()
            && !is_group
            && let Ok(members) = self.list_chat_members(&created.id).await
        {
            participants = members
                .into_iter()
                .filter_map(|member| {
                    Some(ConversationParticipant {
                        user_id: member.user_id?,
                        display_name: member.display_name,
                    })
                })
                .collect();
        }
        let avatar_members = chat_people::avatar_members(participants, current_user_id, !is_group);
        let fallback_title = input
            .recipients
            .first()
            .or_else(|| input.guest_recipients.first())
            .cloned()
            .unwrap_or_default();
        let title = if is_group {
            input
                .topic
                .unwrap_or_else(|| "Conversa em grupo".to_string())
        } else {
            avatar_members
                .first()
                .and_then(|member| member.display_name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(fallback_title)
        };

        Ok(Conversation {
            id: created.id,
            title,
            preview: String::new(),
            last_message_at: None,
            effective_activity_at: None,
            catalog_order: None,
            is_active_meeting: None,
            chat_type: created.chat_type,
            is_unread: Some(false),
            avatar_members,
            has_custom_avatar: false,
            avatar_photo_ref: None,
            activity_moves_chat: None,
        })
    }

    async fn send_graph_message(&self, chat_id: &str, content: &str) -> Result<Message, AppError> {
        let url = chat_messages_url(chat_id)?;
        let payload = SendMessageRequest {
            body: SendMessageBody {
                content_type: "text",
                content,
            },
        };
        let mut request = Request::with_body(
            Method::Post,
            url,
            serde_json::to_value(payload).map_err(|_| {
                AppError::new("graph_request", "A mensagem não pôde ser preparada.")
            })?,
        );
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        let message: GraphMessage = self.request_json(request, "ChatMessage.Send").await?;
        let mut domain = message.into_domain(chat_id, "");
        domain.is_mine = true;
        domain.delivery_state = "sent".to_string();
        Ok(domain)
    }

    async fn send_graph_rich_message(
        &self,
        chat_id: &str,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
    ) -> Result<Message, AppError> {
        if blocks
            .iter()
            .any(|block| matches!(block, OutgoingBlock::File { .. }))
        {
            return self
                .send_graph_file_message(chat_id, blocks, is_important)
                .await;
        }
        let mentions_present = blocks.iter().any(
            |block| matches!(block, OutgoingBlock::Text { mentions, .. } if !mentions.is_empty()),
        );
        let mention_members = if mentions_present {
            match self.chat_service.chat_members(chat_id).await {
                Ok(members) if !members.is_empty() => members,
                _ => self.list_chat_members(chat_id).await?,
            }
        } else {
            Vec::new()
        };
        use base64::Engine as _;
        let mut html = String::new();
        let mut hosted = Vec::new();
        let mut graph_mentions = Vec::new();
        let mut domain_blocks = Vec::new();
        let mut total = 0usize;
        for block in blocks {
            match block {
                OutgoingBlock::Text { text, mentions } => {
                    total = total.saturating_add(text.len());
                    html.push_str("<p>");
                    let rendered = render_outgoing_mentions(
                        &text,
                        mentions,
                        &mention_members,
                        &mut graph_mentions,
                    )?;
                    html.push_str(&rendered.replace('\n', "<br>"));
                    html.push_str("</p>");
                    domain_blocks.push(MessageBlock::Text { text });
                }
                OutgoingBlock::Code { language, code } => {
                    total = total.saturating_add(code.len());
                    html.push_str("<pre><code class=\"language-");
                    html.push_str(&escape_html(&language));
                    html.push_str("\">");
                    html.push_str(&escape_html(&code).replace('\n', "<br>"));
                    html.push_str("</code></pre>");
                    domain_blocks.push(MessageBlock::Code { language, code });
                }
                OutgoingBlock::Quote {
                    message_id,
                    sender_name,
                    time,
                    preview,
                } => {
                    if message_id.trim().is_empty()
                        || message_id.len() > 512
                        || message_id.chars().any(char::is_control)
                        || sender_name.len() > 255
                        || sender_name.chars().any(char::is_control)
                        || time.len() > 64
                        || time.chars().any(char::is_control)
                        || preview.len() > 16_384
                    {
                        return Err(AppError::new(
                            "message_quote_invalid",
                            "A citação da mensagem é inválida.",
                        ));
                    }
                    total = total.saturating_add(
                        message_id.len() + sender_name.len() + time.len() + preview.len(),
                    );
                    html.push_str("<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"");
                    html.push_str(&escape_html(&message_id));
                    html.push_str("\"><strong itemprop=\"mri\">");
                    html.push_str(&escape_html(&sender_name));
                    html.push_str("</strong><span itemprop=\"time\">");
                    html.push_str(&escape_html(&time));
                    html.push_str("</span><p itemprop=\"preview\">");
                    html.push_str(&escape_html(&preview).replace('\n', "<br>"));
                    html.push_str("</p></blockquote>");
                    domain_blocks.push(MessageBlock::Quote {
                        message_id,
                        sender_name: Some(sender_name),
                        time: Some(time),
                        preview,
                        media: Vec::new(),
                    });
                }
                OutgoingBlock::Image {
                    name: _, base64, ..
                } => {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(base64.as_bytes())
                        .map_err(|_| {
                            AppError::new(
                                "message_image_invalid",
                                "Uma das imagens está codificada incorretamente.",
                            )
                        })?;
                    total = total.saturating_add(bytes.len());
                    if bytes.is_empty()
                        || bytes.len() > MAX_MESSAGE_IMAGE_BYTES
                        || total > MAX_MESSAGE_CONTENT_BYTES
                    {
                        return Err(AppError::new(
                            "message_image_size",
                            "As imagens excedem o limite de tamanho permitido.",
                        ));
                    }
                    let content_type = detected_image_type(&bytes).ok_or_else(|| {
                        AppError::new(
                            "message_image_type",
                            "Use uma imagem PNG, JPEG, GIF ou WebP.",
                        )
                    })?;
                    let id = (hosted.len() + 1).to_string();
                    html.push_str(&format!(
                        "<p><img src=\"../hostedContents/{id}/$value\"></p>"
                    ));
                    hosted.push(serde_json::json!({
                        "@microsoft.graph.temporaryId": id,
                        "contentBytes": base64::engine::general_purpose::STANDARD.encode(bytes),
                        "contentType": content_type,
                    }));
                    domain_blocks.push(MessageBlock::Image {
                        source: crate::domain::message_content::ImageSource::Hosted { id },
                        alt: String::new(),
                        width: None,
                        height: None,
                        inline_emoji: false,
                    });
                }
                OutgoingBlock::File { .. } => {
                    return Err(AppError::new(
                        "message_file_not_supported",
                        "O envio de arquivos ainda não está disponível.",
                    ));
                }
            }
        }
        if total > MAX_MESSAGE_CONTENT_BYTES || html.trim().is_empty() {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem está vazia ou excede o tamanho permitido.",
            ));
        }
        let mut payload = serde_json::json!({
            "importance": if is_important { "high" } else { "normal" },
            "body":{"contentType":"html","content":html}
        });
        if !hosted.is_empty() {
            payload["hostedContents"] = serde_json::Value::Array(hosted);
        }
        if !graph_mentions.is_empty() {
            payload["mentions"] = serde_json::Value::Array(graph_mentions);
        }
        let mut request = Request::with_body(Method::Post, chat_messages_url(chat_id)?, payload);
        request
            .headers
            .push(("Content-Type".into(), "application/json".into()));
        let response: GraphMessage = self.request_json(request, "ChatMessage.Send").await?;
        let mut domain = response.into_domain(chat_id, "");
        if domain.content.blocks.is_empty() {
            domain.content.blocks = domain_blocks;
        }
        domain.is_mine = true;
        domain.delivery_state = "sent".into();
        domain.is_important = is_important;
        Ok(domain)
    }

    async fn send_graph_file_message(
        &self,
        chat_id: &str,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
    ) -> Result<Message, AppError> {
        let mut html = String::new();
        let mut body_parts = Vec::new();
        let mut domain_blocks = Vec::new();
        let mut file_inputs = Vec::new();
        let mut total = 0usize;

        for block in blocks {
            match block {
                OutgoingBlock::Text { text, mentions } => {
                    if !mentions.is_empty() {
                        return Err(AppError::new(
                            "message_mention_file_unsupported",
                            "Envie menções e arquivos em mensagens separadas.",
                        ));
                    }
                    total = total.saturating_add(text.len());
                    if text.trim().is_empty() {
                        continue;
                    }
                    html.push_str("<p>");
                    html.push_str(&escape_html(&text).replace('\n', "<br>"));
                    html.push_str("</p>");
                    body_parts.push(text.clone());
                    domain_blocks.push(MessageBlock::Text { text });
                }
                OutgoingBlock::Code { language, code } => {
                    total = total.saturating_add(code.len());
                    if language.trim().is_empty()
                        || language.len() > 32
                        || !language
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '-'))
                    {
                        return Err(AppError::new(
                            "message_language_invalid",
                            "A linguagem do bloco de código é inválida.",
                        ));
                    }
                    if code.is_empty() {
                        continue;
                    }
                    html.push_str("<pre><code class=\"language-");
                    html.push_str(&escape_html(&language));
                    html.push_str("\">");
                    html.push_str(&escape_html(&code).replace('\n', "<br>"));
                    html.push_str("</code></pre>");
                    body_parts.push("Bloco de código".to_owned());
                    domain_blocks.push(MessageBlock::Code {
                        language: language.to_ascii_lowercase(),
                        code,
                    });
                }
                OutgoingBlock::File { path, name } => {
                    if path.trim().is_empty()
                        || path.len() > 4096
                        || path.chars().any(char::is_control)
                    {
                        return Err(AppError::new(
                            "chat_file_path",
                            "O caminho do arquivo selecionado é inválido.",
                        ));
                    }
                    let name = name.trim();
                    if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) {
                        return Err(AppError::new(
                            "chat_file_name",
                            "O nome do arquivo é inválido.",
                        ));
                    }
                    body_parts.push(format!("📎 {name}"));
                    file_inputs.push((path, name.to_owned()));
                }
                OutgoingBlock::Quote {
                    message_id,
                    sender_name,
                    time,
                    preview,
                } => {
                    if message_id.trim().is_empty()
                        || message_id.len() > 512
                        || message_id.chars().any(char::is_control)
                        || sender_name.len() > 255
                        || sender_name.chars().any(char::is_control)
                        || time.len() > 64
                        || time.chars().any(char::is_control)
                        || preview.len() > 16_384
                    {
                        return Err(AppError::new(
                            "message_quote_invalid",
                            "A citação da mensagem é inválida.",
                        ));
                    }
                    total = total.saturating_add(
                        message_id.len() + sender_name.len() + time.len() + preview.len(),
                    );
                    html.push_str("<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"");
                    html.push_str(&escape_html(&message_id));
                    html.push_str("\"><strong itemprop=\"mri\">");
                    html.push_str(&escape_html(&sender_name));
                    html.push_str("</strong><span itemprop=\"time\">");
                    html.push_str(&escape_html(&time));
                    html.push_str("</span><p itemprop=\"preview\">");
                    html.push_str(&escape_html(&preview).replace('\n', "<br>"));
                    html.push_str("</p></blockquote>");
                    body_parts.push(format!("{}: {}", sender_name, preview));
                    domain_blocks.push(MessageBlock::Quote {
                        message_id,
                        sender_name: Some(sender_name),
                        time: Some(time),
                        preview,
                        media: Vec::new(),
                    });
                }
                OutgoingBlock::Image { .. } => {
                    return Err(AppError::new(
                        "chat_file_image_mixed",
                        "Envie imagens/GIFs em uma mensagem separada dos arquivos.",
                    ));
                }
            }
            if total > MAX_MESSAGE_CONTENT_BYTES {
                return Err(AppError::new(
                    "message_content_invalid",
                    "A mensagem excede o tamanho permitido.",
                ));
            }
        }
        if file_inputs.is_empty() {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem não contém arquivos.",
            ));
        }

        let user = self.get_current_user().await?;
        let display_name = user
            .display_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("Você");
        let members = self.chat_service.chat_members(chat_id).await?;
        let mut recipients = members
            .into_iter()
            .filter_map(|member| member.user_id)
            .filter(|id| !same_user(id, &user.id))
            .collect::<Vec<_>>();
        recipients.sort_unstable();
        recipients.dedup_by(|left, right| same_user(left, right));

        let mut uploaded = Vec::with_capacity(file_inputs.len());
        for (path, name) in file_inputs {
            match self.upload_chat_file(&path, &name).await {
                Ok(file) => uploaded.push(file),
                Err(error) => {
                    for file in &uploaded {
                        let _ = self.delete_chat_file(file).await;
                    }
                    return Err(error);
                }
            }
        }
        for file in &uploaded {
            if let Err(error) = self.share_chat_file(file, &recipients).await {
                for uploaded_file in &uploaded {
                    let _ = self.delete_chat_file(uploaded_file).await;
                }
                return Err(error);
            }
        }

        let properties = files::teams_file_properties(&uploaded);
        let message_id = match self
            .chat_service
            .post_file_message(chat_id, &html, display_name, &properties, is_important)
            .await
        {
            Ok(id) => id,
            Err(error) => {
                for file in &uploaded {
                    let _ = self.delete_chat_file(file).await;
                }
                return Err(error);
            }
        };
        let created_at = message_id
            .parse::<i64>()
            .ok()
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
            .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
        let body = body_parts.join("\n");
        let mut message = Message::pending(
            message_id,
            chat_id.to_owned(),
            display_name.to_owned(),
            body,
        );
        message.sender_id = Some(user.id);
        message.created_at = created_at;
        message.delivery_state = "sent".to_owned();
        message.is_important = is_important;
        message.content.blocks = domain_blocks;
        message.content.attachments = files::teams_file_attachments(&uploaded);
        Ok(message)
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatNotificationPreferences {
    pub chat_messages_banner: bool,
    pub personal_mentions_banner: bool,
    pub everyone_mentions_banner: bool,
    pub show_preview: bool,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatNotificationDeliverySettings {
    pub alerts_muted: bool,
    pub desktop_override: &'static str,
}

fn parse_chat_notification_delivery_settings(
    thread: &serde_json::Value,
) -> ChatNotificationDeliverySettings {
    let alerts_muted = thread["properties"]["alerts"].as_str() == Some("false");
    let override_value = thread["properties"]["conversationNotificationSettings"]
        .as_str()
        .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok())
        .and_then(|value| {
            value
                .get("dskNotif")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        });
    let desktop_override = match override_value.as_deref() {
        Some("On") => "on",
        Some("Off") => "off",
        _ => "inherit",
    };
    ChatNotificationDeliverySettings {
        alerts_muted,
        desktop_override,
    }
}

#[cfg(test)]
mod notification_delivery_settings_tests {
    use super::parse_chat_notification_delivery_settings;
    use serde_json::json;

    #[test]
    fn reads_chat_alerts_and_desktop_override_without_inventing_unknown_values() {
        let muted = parse_chat_notification_delivery_settings(&json!({
            "properties": {"alerts": "false", "conversationNotificationSettings": "{\"dskNotif\":\"Off\"}"}
        }));
        assert!(muted.alerts_muted);
        assert_eq!(muted.desktop_override, "off");

        let explicit_on = parse_chat_notification_delivery_settings(&json!({
            "properties": {"alerts": "true", "conversationNotificationSettings": "{\"dskNotif\":\"On\"}"}
        }));
        assert!(!explicit_on.alerts_muted);
        assert_eq!(explicit_on.desktop_override, "on");

        let inherited = parse_chat_notification_delivery_settings(&json!({"properties": {}}));
        assert!(!inherited.alerts_muted);
        assert_eq!(inherited.desktop_override, "inherit");
    }
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn render_outgoing_mentions(
    text: &str,
    mut mentions: Vec<OutgoingMention>,
    members: &[ChatMember],
    graph_mentions: &mut Vec<serde_json::Value>,
) -> Result<String, AppError> {
    if mentions.is_empty() {
        return Ok(escape_html(text));
    }
    if mentions.len() > 50 {
        return Err(AppError::new(
            "message_mentions_limit",
            "Use até 50 menções em uma mensagem.",
        ));
    }
    mentions.sort_by_key(|mention| mention.start);
    let mut output = String::new();
    let mut cursor = 0usize;
    for mention in mentions {
        let end_offset = mention.start.checked_add(mention.length).ok_or_else(|| {
            AppError::new(
                "message_mention_invalid",
                "Uma menção da mensagem é inválida.",
            )
        })?;
        let start = utf16_offset_to_byte(text, mention.start).ok_or_else(|| {
            AppError::new(
                "message_mention_invalid",
                "Uma menção da mensagem é inválida.",
            )
        })?;
        let end = utf16_offset_to_byte(text, end_offset).ok_or_else(|| {
            AppError::new(
                "message_mention_invalid",
                "Uma menção da mensagem é inválida.",
            )
        })?;
        if start < cursor || end <= start || end > text.len() {
            return Err(AppError::new(
                "message_mention_invalid",
                "Uma menção da mensagem é inválida.",
            ));
        }
        let member = members
            .iter()
            .find(|member| {
                member
                    .user_id
                    .as_deref()
                    .is_some_and(|id| same_user(id, &mention.user_id))
            })
            .ok_or_else(|| {
                AppError::new(
                    "message_mention_member",
                    "A pessoa escolhida não pertence mais a esta conversa.",
                )
            })?;
        let member_user_id = member.user_id.as_deref().ok_or_else(|| {
            AppError::new(
                "message_mention_member",
                "Não foi possível confirmar a identidade da pessoa nesta conversa.",
            )
        })?;
        let display_name = member
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| {
                !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
            })
            .ok_or_else(|| {
                AppError::new(
                    "message_mention_member",
                    "Não foi possível confirmar o nome da pessoa nesta conversa.",
                )
            })?;
        let selected_text = &text[start..end];
        if selected_text != format!("@{display_name}") {
            return Err(AppError::new(
                "message_mention_invalid",
                "O texto de uma menção foi alterado. Escolha a pessoa novamente.",
            ));
        }
        output.push_str(&escape_html(&text[cursor..start]));
        let id = graph_mentions.len();
        output.push_str(&format!(
            "@<at id=\"{id}\">{}</at>",
            escape_html(display_name)
        ));
        graph_mentions.push(serde_json::json!({
            "id": id,
            "mentionText": display_name,
            "mentioned": {"user": {
                "displayName": display_name,
                "id": member_user_id,
                "userIdentityType": "aadUser"
            }}
        }));
        cursor = end;
    }
    output.push_str(&escape_html(&text[cursor..]));
    Ok(output)
}

fn utf16_offset_to_byte(text: &str, target: usize) -> Option<usize> {
    let mut offset = 0usize;
    for (byte, character) in text.char_indices() {
        if offset == target {
            return Some(byte);
        }
        offset = offset.checked_add(character.len_utf16())?;
        if offset > target {
            return None;
        }
    }
    (offset == target).then_some(text.len())
}

pub(crate) fn detected_image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.get(0..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

pub(crate) fn stable_message_image_identity(
    chat: &str,
    message: &str,
    kind: &str,
    value: &str,
) -> String {
    if matches!(kind, "hosted" | "discover") {
        return format!("{kind}\0{chat}\0{message}\0{value}");
    }
    if kind == "teams" {
        if let Some((source_chat, message, id)) =
            message_content::graph_hosted_image_reference(value)
            && source_chat == chat
        {
            return format!("hosted\0{source_chat}\0{message}\0{id}");
        }
        // AMS uses an opaque object ID and a view name in its path. A
        // refreshed query string does not identify a different AMS view.
        if (chatsvc::is_ams_image_url(value) || message_content::is_custom_emoji_image_url(value))
            && let Ok(url) = Url::parse(value)
        {
            return format!("ams\0{}", &url[..url::Position::AfterPath]);
        }
    }
    format!("{kind}\0{value}")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphUser {
    id: String,
    display_name: Option<String>,
    mail: Option<String>,
    user_principal_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ODataPage<T> {
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink")]
    next_link: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChat {
    id: String,
    #[serde(rename = "chatType")]
    chat_type: String,
    topic: Option<String>,
    #[serde(default)]
    members: Vec<GraphChatMember>,
    last_message_preview: Option<GraphChatPreview>,
    viewpoint: Option<GraphChatViewpoint>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChatPreview {
    created_date_time: Option<String>,
    is_deleted: Option<bool>,
    message_type: Option<String>,
    body: Option<GraphBody>,
    from: Option<GraphFrom>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChatViewpoint {
    last_message_read_date_time: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GraphPinnedChatMessageInfo {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChatMember {
    id: Option<String>,
    user_id: Option<String>,
    tenant_id: Option<String>,
    display_name: Option<String>,
    email: Option<String>,
    #[serde(default)]
    roles: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChatTab {
    id: String,
    display_name: String,
    web_url: Option<String>,
    teams_app: Option<GraphChatTabApp>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChatTabApp {
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChatInstalledApp {
    teams_app_definition: Option<GraphChatAppDefinition>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChatAppDefinition {
    teams_app_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphMessage {
    id: String,
    reply_to_id: Option<String>,
    created_date_time: Option<String>,
    last_modified_date_time: Option<String>,
    deleted_date_time: Option<String>,
    from: Option<GraphFrom>,
    body: Option<GraphBody>,
    message_type: Option<String>,
    importance: Option<String>,
    #[serde(rename = "eventDetail")]
    event_detail: Option<serde_json::Value>,
    attachments: Option<Vec<serde_json::Value>>,
    mentions: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    hosted_contents: Vec<GraphHostedContent>,
    #[serde(default)]
    reactions: Option<Vec<GraphMessageReaction>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphHostedContent {
    id: String,
    #[serde(rename = "@microsoft.graph.temporaryId")]
    temporary_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GraphMessageReaction {
    reaction_type: Option<String>,
    display_name: Option<String>,
    reaction_content_url: Option<String>,
    user: Option<GraphReactionIdentitySet>,
    created_date_time: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GraphReactionIdentitySet {
    user: Option<GraphUserFrom>,
}

#[derive(Debug, Deserialize)]
struct GraphFrom {
    user: Option<GraphUserFrom>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphUserFrom {
    id: Option<String>,
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GraphBody {
    content: Option<String>,
    #[serde(rename = "contentType")]
    content_type: Option<String>,
}

impl GraphBody {
    fn text(&self) -> String {
        let content = self.content.as_deref().unwrap_or_default();
        if self.content_type.as_deref() == Some("text") {
            content.to_owned()
        } else {
            message_content::plain_text_with_inline_emoji(content)
        }
    }

    fn sidebar_preview(&self) -> String {
        let content = self.content.as_deref().unwrap_or_default();
        if self.content_type.as_deref() == Some("text") {
            let text = content.trim();
            return if is_standalone_http_url(text) {
                "Compartilhou um link".to_owned()
            } else {
                text.to_owned()
            };
        }

        let structured = message_content::parse_message_content(content, Vec::new(), Vec::new());
        let preview = structured.preview();
        if !preview.trim().is_empty() {
            return preview;
        }

        let text = message_content::plain_text_with_inline_emoji(content);
        if is_standalone_http_url(text.trim()) {
            "Compartilhou um link".to_owned()
        } else {
            text.trim().to_owned()
        }
    }

    fn is_plain_text_editable(&self) -> bool {
        if !matches!(self.content_type.as_deref(), Some("text" | "html")) {
            return false;
        }
        let content = self.content.as_deref().unwrap_or_default();
        let normalized = content.to_ascii_lowercase();
        ![
            "<img",
            "<at",
            "<a ",
            "<a>",
            "<a\t",
            "<a\n",
            "<video",
            "<audio",
            "<iframe",
            "data:image",
        ]
        .iter()
        .any(|marker| normalized.contains(marker))
    }
}

impl GraphChat {
    fn unread_state(&self, current_user_id: &str) -> Option<bool> {
        let preview = self.last_message_preview.as_ref()?;
        if preview.is_deleted == Some(true)
            || preview.message_type.as_deref().is_some_and(|message_type| {
                message_type.eq_ignore_ascii_case("systemEvent")
                    || message_type.eq_ignore_ascii_case("chatEvent")
                    || message_type.eq_ignore_ascii_case("systemEventMessage")
            })
        {
            return Some(false);
        }

        let preview_created_at = preview.created_date_time.as_deref()?;
        let sender_id = preview
            .from
            .as_ref()
            .and_then(|from| from.user.as_ref())
            .and_then(|sender| sender.id.as_deref());
        let last_from_me = sender_id.is_some_and(|sender| same_user(sender, current_user_id));
        if last_from_me {
            return Some(false);
        }

        if let Some(last_read_at) = self
            .viewpoint
            .as_ref()
            .and_then(|viewpoint| viewpoint.last_message_read_date_time.as_deref())
        {
            return compare_graph_timestamps(preview_created_at, last_read_at);
        }

        // A missing read horizon means Teams has no recorded read time for this
        // chat. Match the native read-horizon behavior: an incoming last message
        // is unread, while our own last message is not.
        let sender_id = sender_id?;
        Some(!same_user(sender_id, current_user_id))
    }

    fn into_conversation(self, current_user_id: &str) -> Conversation {
        let is_unread = self.unread_state(current_user_id);
        // Graph occasionally reports a meeting thread as a group chat. The
        // Teams thread id is the stable discriminator used by the chat service.
        let chat_type = if self.id.to_ascii_lowercase().starts_with("19:meeting_") {
            "meeting"
        } else {
            if self.chat_type.eq_ignore_ascii_case("oneOnOne") {
                "oneOnOne"
            } else if self.chat_type.eq_ignore_ascii_case("meeting") {
                "meeting"
            } else {
                "group"
            }
        };
        let topic = self
            .topic
            .map(|topic| topic.trim().to_owned())
            .filter(|topic| {
                !topic.is_empty()
                    && !(chat_type == "oneOnOne" && topic.eq_ignore_ascii_case("chat individual"))
            });
        // Keep a named non-user participant (for example, a bot) available as the
        // direct-chat title even though it must not enter the user avatar/presence path.
        let named_peer = (chat_type == "oneOnOne")
            .then(|| {
                self.members
                    .iter()
                    .filter(|member| {
                        let id = member.user_id.as_deref().or(member.id.as_deref());
                        !id.is_some_and(|id| {
                            let normalized = id.strip_prefix("8:orgid:").unwrap_or(id);
                            same_user(normalized, current_user_id)
                        })
                    })
                    .find_map(|member| {
                        member
                            .display_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned)
                    })
            })
            .flatten();
        let preview_sender_label = self
            .last_message_preview
            .as_ref()
            .and_then(|preview| preview.from.as_ref())
            .and_then(|from| from.user.as_ref())
            .and_then(|sender| {
                let sender_id = sender.id.as_deref();
                if sender_id.is_some_and(|id| same_user(id, current_user_id)) {
                    return Some("Você".to_owned());
                }
                sender
                    .display_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .and_then(|name| name.split_whitespace().next())
                    .map(str::to_owned)
                    .or_else(|| {
                        let sender_id = sender_id?;
                        self.members
                            .iter()
                            .find(|member| {
                                member
                                    .user_id
                                    .as_deref()
                                    .or(member.id.as_deref())
                                    .is_some_and(|member_id| same_user(member_id, sender_id))
                            })
                            .and_then(|member| member.display_name.as_deref())
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .and_then(|name| name.split_whitespace().next())
                            .map(str::to_owned)
                    })
            });
        let mut members: Vec<_> = self
            .members
            .into_iter()
            .filter_map(|member| {
                Some(ConversationParticipant {
                    user_id: member.user_id?,
                    display_name: member.display_name,
                })
            })
            .collect();
        if chat_type == "oneOnOne"
            && let Some(peer) = chat_people::direct_chat_peer(&self.id, current_user_id)
            && !members
                .iter()
                .any(|member| same_user(&member.user_id, peer))
        {
            members.push(ConversationParticipant {
                user_id: peer.to_owned(),
                display_name: None,
            });
        }
        let avatar_members =
            chat_people::avatar_members(members, current_user_id, chat_type == "oneOnOne");
        let member_names = avatar_members
            .iter()
            .filter_map(|member| member.display_name.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .take(3)
            .collect::<Vec<_>>();
        let title = topic
            .or_else(|| match chat_type {
                "oneOnOne" => member_names
                    .first()
                    .map(|name| (*name).to_owned())
                    .or_else(|| named_peer.clone()),
                "meeting" => Some("Reunião".to_owned()),
                _ if !member_names.is_empty() => Some(member_names.join(", ")),
                _ => None,
            })
            .unwrap_or_else(|| match chat_type {
                "oneOnOne" => "Chat individual".to_owned(),
                "meeting" => "Reunião".to_owned(),
                _ => "Chat em grupo".to_owned(),
            });
        let preview = self
            .last_message_preview
            .as_ref()
            .map(|message| {
                if message.is_deleted == Some(true) {
                    DELETED_MESSAGE_LABEL.to_owned()
                } else {
                    let body = message
                        .body
                        .as_ref()
                        .map(GraphBody::sidebar_preview)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    if body.is_empty() {
                        return String::new();
                    }
                    let sender_is_self = message
                        .from
                        .as_ref()
                        .and_then(|from| from.user.as_ref())
                        .and_then(|sender| sender.id.as_deref())
                        .is_some_and(|sender_id| same_user(sender_id, current_user_id));
                    let is_media_preview = body.starts_with("Enviou ")
                        || body.starts_with("Compartilhou um link")
                        || body.starts_with("Compartilhou cartões");
                    match (
                        sender_is_self,
                        chat_type != "oneOnOne" || is_media_preview,
                        preview_sender_label.as_deref(),
                    ) {
                        (true, _, _) => format!("Você: {body}"),
                        (false, true, Some(name)) if !name.eq_ignore_ascii_case("Você") => {
                            format!("{name}: {body}")
                        }
                        _ => body,
                    }
                }
            })
            .unwrap_or_default();
        let last_message_at = self
            .last_message_preview
            .as_ref()
            .and_then(|message| message.created_date_time.as_deref())
            .filter(|value| chrono::DateTime::parse_from_rfc3339(value).is_ok())
            .map(normalize_timestamp);
        let effective_activity_at = last_message_at.clone().filter(|_| {
            chat_type != "meeting"
                || self.last_message_preview.as_ref().is_some_and(|preview| {
                    preview.from.is_some() || preview.is_deleted == Some(true)
                })
        });

        Conversation {
            id: self.id,
            title,
            preview,
            last_message_at,
            effective_activity_at,
            catalog_order: None,
            is_active_meeting: None,
            chat_type: chat_type.to_owned(),
            is_unread,
            avatar_members,
            has_custom_avatar: false,
            avatar_photo_ref: None,
            activity_moves_chat: None,
        }
    }
}

#[derive(serde::Serialize)]
struct SendMessageRequest<'a> {
    body: SendMessageBody<'a>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateGraphChatRequest {
    chat_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    topic: Option<String>,
    members: Vec<CreateGraphChatMember>,
}

#[derive(serde::Serialize)]
struct CreateGraphChatMember {
    #[serde(rename = "@odata.type")]
    odata_type: &'static str,
    roles: Vec<&'static str>,
    #[serde(rename = "user@odata.bind")]
    user_odata_bind: String,
}

fn create_chat_member(user_binding: String, role: &'static str) -> CreateGraphChatMember {
    CreateGraphChatMember {
        odata_type: "#microsoft.graph.aadUserConversationMember",
        roles: vec![role],
        user_odata_bind: user_binding,
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageBody<'a> {
    content_type: &'static str,
    content: &'a str,
}

impl MessageRemote for GraphClient {
    fn chat_details(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Conversation> {
        Box::pin(async move {
            if let Ok(chat) = self
                .chat_service
                .chat_details(&chat_id, &current_user_id)
                .await
            {
                return Ok(chat);
            }
            let url = graph_url(&["chats", &chat_id])?;
            let chat: GraphChat = self.get_json(&url, "Chat.ReadBasic").await?;
            if chat.id != chat_id {
                return Err(AppError::new(
                    "section_chat_unavailable",
                    "O Teams não retornou esta conversa.",
                ));
            }
            Ok(chat.into_conversation(&current_user_id))
        })
    }

    fn current_user(&self) -> RemoteFuture<'_, RemoteUser> {
        Box::pin(async move {
            let user = GraphClient::get_current_user(self).await?;
            Ok(RemoteUser { id: user.id })
        })
    }

    fn list_chats(
        &self,
        current_user_id: String,
        next_link: Option<String>,
    ) -> RemoteFuture<'_, RemoteChatPage> {
        Box::pin(async move {
            self.list_chats_page(&current_user_id, next_link.as_deref())
                .await
        })
    }

    fn chat_unread_states(
        &self,
        current_user_id: String,
        chat_ids: Vec<String>,
    ) -> RemoteFuture<'_, Vec<ChatUnreadState>> {
        Box::pin(async move {
            self.list_graph_chat_unread_states(&current_user_id, &chat_ids)
                .await
        })
    }

    fn list_saved_messages(&self) -> RemoteFuture<'_, Vec<crate::domain::message::SavedMessage>> {
        Box::pin(async move { self.chat_service.list_saved_messages().await })
    }

    fn allow_priority_messages(&self) -> RemoteFuture<'_, bool> {
        Box::pin(async move { self.chat_service.allow_priority_messages().await })
    }

    fn set_saved_message(
        &self,
        conversation_id: String,
        root_id: String,
        message_id: String,
        saved: bool,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.chat_service
                .set_saved_message(&conversation_id, &root_id, &message_id, saved)
                .await
        })
    }

    fn search_chat_messages(
        &self,
        query: String,
        offset: usize,
    ) -> RemoteFuture<'_, ChatMessageSearchPage> {
        Box::pin(async move { search::search_chat_messages(self, &query, offset).await })
    }

    fn search_message_context(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Vec<Message>> {
        Box::pin(async move {
            self.chat_service
                .search_message_context(&chat_id, &message_id, &current_user_id)
                .await
        })
    }

    fn chat_members(&self, chat_id: String) -> RemoteFuture<'_, Vec<ChatMember>> {
        Box::pin(async move {
            match self.chat_service.chat_members(&chat_id).await {
                Ok(members) if !members.is_empty() => Ok(members),
                _ => self.list_chat_members(&chat_id).await,
            }
        })
    }

    fn chat_call_targets(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Vec<String>> {
        Box::pin(async move {
            let resource = ["chats", &chat_id, "members"];
            let mut next_url = Some(chat_members_url(&chat_id)?);
            let mut visited = HashSet::new();
            let mut targets = Vec::new();
            while let Some(page_url) = next_url {
                if !visited.insert(page_url.clone()) {
                    return Err(AppError::new(
                        "graph_cursor",
                        "A paginação dos participantes da chamada é inválida.",
                    ));
                }
                if visited.len() > MAX_CHAT_MEMBER_PAGES {
                    return Err(AppError::new(
                        "chat_call_member_page_limit",
                        "O chat possui páginas demais de participantes para iniciar a chamada.",
                    ));
                }
                if visited.len() > 1 {
                    validate_graph_collection_cursor(&page_url, &resource)?;
                }
                let page: ODataPage<GraphChatMember> =
                    self.get_json(&page_url, "Chat.ReadBasic").await?;
                for member in page.value {
                    if member
                        .user_id
                        .as_deref()
                        .is_some_and(|id| same_user(id, &current_user_id))
                    {
                        continue;
                    }
                    let Some(email) = member.email.map(|value| value.trim().to_owned()) else {
                        continue;
                    };
                    if !email.is_empty()
                        && email.len() <= 320
                        && email.contains('@')
                        && !email.chars().any(|character| {
                            character.is_whitespace()
                                || character.is_control()
                                || matches!(character, ',' | '&' | '=' | '?' | '#')
                        })
                        && !targets
                            .iter()
                            .any(|existing: &String| existing.eq_ignore_ascii_case(&email))
                    {
                        targets.push(email);
                    }
                }
                next_url = page.next_link;
            }
            if targets.is_empty() {
                return Err(AppError::new(
                    "chat_call_no_targets",
                    "O Graph não retornou o e-mail dos participantes. Não é possível iniciar uma chamada direta para este chat.",
                ));
            }
            Ok(targets)
        })
    }

    fn chat_tabs(&self, chat_id: String) -> RemoteFuture<'_, Vec<ChatTab>> {
        Box::pin(async move {
            let resource = ["chats", &chat_id, "tabs"];
            let mut url = Url::parse(&graph_url(&resource)?)
                .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
            url.query_pairs_mut().append_pair("$expand", "teamsApp");
            let mut next_url = Some(url.to_string());
            let mut visited = HashSet::new();
            let mut tabs = Vec::new();
            while let Some(page_url) = next_url {
                if !visited.insert(page_url.clone()) {
                    return Err(AppError::new(
                        "graph_cursor",
                        "A paginação das guias desta conversa é inválida.",
                    ));
                }
                if visited.len() > MAX_CHAT_TAB_PAGES {
                    return Err(AppError::new(
                        "chat_tabs_page_limit",
                        "A conversa possui mais páginas de guias do que o limite de leitura desta tela.",
                    ));
                }
                if visited.len() > 1 {
                    validate_graph_collection_cursor(&page_url, &resource)?;
                }
                let page: ODataPage<GraphChatTab> = self
                    .request_json(Request::get(page_url), "TeamsTab.Read.All")
                    .await?;
                tabs.extend(page.value.into_iter().map(|tab| ChatTab {
                    id: tab.id,
                    display_name: tab.display_name,
                    app_name: tab.teams_app.and_then(|app| app.display_name),
                    web_url: tab.web_url,
                }));
                next_url = page.next_link;
            }
            Ok(tabs)
        })
    }

    fn add_chat_website_tab(
        &self,
        chat_id: String,
        display_name: String,
        website_url: String,
    ) -> RemoteFuture<'_, ChatTab> {
        Box::pin(async move {
            let installed_now = self.ensure_website_tab_app_installed(&chat_id).await?;
            let url = graph_url(&["chats", &chat_id, "tabs"])?;
            let app_binding = graph_url(&["appCatalogs", "teamsApps", WEBSITE_TAB_APP_ID])?;
            let mut request = Request::with_body(
                Method::Post,
                url,
                json!({
                    "displayName": display_name,
                    "teamsApp@odata.bind": app_binding,
                    "configuration": {
                        "contentUrl": website_url,
                        "websiteUrl": website_url,
                    }
                }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self
                .request(request, "TeamsTab.Create")
                .await
                .map_err(|error| {
                    if installed_now {
                        AppError::new(
                            error.code,
                            format!(
                                "O app Website foi instalado nesta conversa, mas a guia não foi criada. {}",
                                error.message
                            ),
                        )
                    } else {
                        error
                    }
                })?;
            if response.status != 201 {
                return Err(AppError::new(
                    "chat_tab_create",
                    if installed_now {
                        "O app Website foi instalado, mas o Graph não confirmou a criação da guia."
                    } else {
                        "O Graph não confirmou a criação da guia de site."
                    },
                ));
            }
            let tab: GraphChatTab = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "chat_tab_create_response",
                    if installed_now {
                        "O app Website foi instalado e a guia pode ter sido criada, mas o Graph retornou uma confirmação inválida. Atualize a lista de guias."
                    } else {
                        "O Graph retornou uma confirmação inválida para a nova guia. Atualize a lista de guias."
                    },
                )
            })?;
            if tab.id.trim().is_empty() {
                return Err(AppError::new(
                    "chat_tab_create_response",
                    "O Graph não retornou o identificador da guia criada. Atualize a lista de guias.",
                ));
            }
            Ok(ChatTab {
                id: tab.id,
                display_name: tab.display_name,
                app_name: tab.teams_app.and_then(|app| app.display_name),
                web_url: tab.web_url,
            })
        })
    }

    fn delete_chat_tab(&self, chat_id: String, tab_id: String) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&["chats", &chat_id, "tabs", &tab_id])?;
            let response = self
                .request(Request::delete(url), "TeamsTab.ReadWriteForChat")
                .await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "chat_tab_delete",
                    "O Graph não confirmou a remoção da guia desta conversa.",
                ));
            }
            Ok(())
        })
    }

    fn create_chat(
        &self,
        current_user_id: String,
        input: CreateChatInput,
    ) -> RemoteFuture<'_, Conversation> {
        Box::pin(async move { self.create_graph_chat(&current_user_id, input).await })
    }

    fn rename_group_chat(&self, chat_id: String, topic: String) -> RemoteFuture<'_, String> {
        Box::pin(async move {
            let url = graph_url(&["chats", &chat_id])?;
            let mut request = Request::with_body(Method::Patch, url, json!({ "topic": topic }));
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "Chat.ReadWrite").await?;
            if response.status != 200 {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph não confirmou a alteração do nome do grupo.",
                ));
            }
            let confirmed = response
                .body
                .get("topic")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    AppError::new(
                        "graph_response",
                        "O Graph não retornou o novo nome do grupo.",
                    )
                })?;
            if confirmed != topic {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph retornou um nome de grupo diferente do solicitado.",
                ));
            }
            Ok(confirmed.to_string())
        })
    }

    fn remove_group_chat_member(&self, chat_id: String, user_id: String) -> RemoteFuture<'_, ()> {
        Box::pin(async move { self.remove_graph_chat_member(&chat_id, &user_id).await })
    }

    fn add_group_chat_member(
        &self,
        chat_id: String,
        user_id: String,
        share_history: bool,
        add_as_guest: bool,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.add_graph_chat_member(&chat_id, &user_id, share_history, add_as_guest)
                .await
        })
    }

    fn latest_messages(
        &self,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage> {
        Box::pin(async move { self.latest_messages_page(&chat_id, &current_user_id).await })
    }

    fn older_messages(
        &self,
        next_link: String,
        chat_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, RemoteMessagePage> {
        Box::pin(async move {
            if let Some(graph_cursor) = next_link.strip_prefix(GRAPH_MESSAGE_NEXT_PREFIX) {
                match self
                    .list_graph_messages_page(&chat_id, &current_user_id, Some(graph_cursor))
                    .await
                {
                    Ok(page) => Ok(page),
                    // Graph Chat.Read is an optional recovery path. If its
                    // grant is missing/revoked, stop this cursor cleanly and
                    // keep the already-persisted ChatSvc/Turso window usable.
                    Err(error)
                        if error.code == "graph_forbidden"
                            || error.code == "graph_scope_unavailable" =>
                    {
                        Ok(RemoteMessagePage {
                            messages: Vec::new(),
                            next_link: None,
                        })
                    }
                    Err(error) => Err(error),
                }
            } else {
                let mut chat_service_page = self
                    .chat_service
                    .older_messages_page(&next_link, &chat_id, &current_user_id)
                    .await?;
                if !chat_service_page.messages.is_empty() {
                    self.enrich_chat_service_event_names(&mut chat_service_page.messages)
                        .await;
                    return Ok(chat_service_page);
                }
                // A valid ChatSvc cursor that yields no rows is the end of
                // that server history window. Do not route the page through
                // optional Graph Chat.Read: the Teams app can read chat history
                // from ChatSvc without that separate Graph grant.
                Ok(RemoteMessagePage {
                    messages: Vec::new(),
                    next_link: None,
                })
            }
        })
    }

    fn send_message(&self, chat_id: String, content: String) -> RemoteFuture<'_, Message> {
        Box::pin(async move { self.send_graph_message(&chat_id, &content).await })
    }

    fn send_rich_message(
        &self,
        chat_id: String,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
    ) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            self.send_graph_rich_message(&chat_id, blocks, is_important)
                .await
        })
    }

    fn mark_chat_unread(
        &self,
        chat_id: String,
        current_user_id: String,
        last_message_read_date_time: Option<String>,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.mark_graph_chat_unread(
                &chat_id,
                &current_user_id,
                last_message_read_date_time.as_deref(),
            )
            .await
        })
    }

    fn set_chat_hidden(
        &self,
        chat_id: String,
        current_user_id: String,
        hidden: bool,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.set_graph_chat_hidden(&chat_id, &current_user_id, hidden)
                .await
        })
    }

    fn set_chat_muted(&self, chat_id: String, muted: bool) -> RemoteFuture<'_, ()> {
        Box::pin(async move { self.chat_service.set_chat_muted(&chat_id, muted).await })
    }

    fn clear_chat_history(&self, chat_id: String, cleared_until_ms: i64) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.chat_service
                .clear_chat_history(&chat_id, cleared_until_ms)
                .await
        })
    }

    fn chat_muted(&self, chat_id: String) -> RemoteFuture<'_, bool> {
        Box::pin(async move { self.chat_service.chat_muted(&chat_id).await })
    }

    fn pinned_chat_message_ids(&self, chat_id: String) -> RemoteFuture<'_, Vec<String>> {
        Box::pin(async move {
            let result = self.list_graph_pinned_chat_message_ids(&chat_id).await;
            if !matches!(&result, Err(error) if chat_read_scope_unavailable(error)) {
                return result;
            }

            let session = self.auth.session().await?;
            let pins = chatsvc::Pins::new(&session)
                .chat_pins(&chat_id)
                .await
                .map_err(|error| match error {
                    chatsvc::Error::AccessDenied => {
                        AppError::new("teams_forbidden", error.to_string())
                    }
                    chatsvc::Error::Session(error) => map_teams_session_error(error),
                    _ => AppError::new("pinned_messages_unavailable", error.to_string()),
                })?;
            let mut seen = HashSet::new();
            Ok(pins
                .into_iter()
                .map(|pin| pin.message_id)
                .filter(|id| {
                    !id.trim().is_empty()
                        && id.len() <= 512
                        && !id.chars().any(char::is_control)
                        && seen.insert(id.clone())
                })
                .collect())
        })
    }

    fn set_chat_message_pinned(
        &self,
        chat_id: String,
        message_id: String,
        pinned: bool,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            self.set_graph_chat_message_pinned(&chat_id, &message_id, pinned)
                .await
        })
    }

    fn chat_message_by_id(
        &self,
        chat_id: String,
        message_id: String,
        current_user_id: String,
    ) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            let result = self
                .get_graph_chat_message_by_id(&chat_id, &message_id, &current_user_id)
                .await;
            if !matches!(&result, Err(error) if chat_read_scope_unavailable(error)) {
                return result;
            }
            self.chat_service
                .search_message_context(&chat_id, &message_id, &current_user_id)
                .await?
                .into_iter()
                .find(|message| message.id == message_id)
                .ok_or_else(|| {
                    AppError::new(
                        "message_context_missing",
                        "O Teams não retornou a mensagem solicitada.",
                    )
                })
        })
    }

    fn change_message_reaction(
        &self,
        chat_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            let action = if remove {
                "unsetReaction"
            } else {
                "setReaction"
            };
            let url = graph_url(&["chats", &chat_id, "messages", &message_id, action])?;
            let mut request =
                Request::with_body(Method::Post, url, json!({ "reactionType": reaction_type }));
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            self.mutate_message(request).await?;
            // The documented 204 confirms this actor's reaction mutation. A
            // follow-up GET would require the separate optional Chat.Read grant
            // and could falsely turn a successful write into a UI rollback.
            Ok(())
        })
    }

    fn edit_message(&self, message: &Message, body: String) -> RemoteFuture<'_, ()> {
        let chat_id = message.chat_id.clone();
        let message_id = message.id.clone();
        let sender_id = message.sender_id.clone();
        let expected_body = message.body.clone();
        Box::pin(async move {
            let url = graph_url(&["chats", &chat_id, "messages", &message_id])?;
            let original: GraphMessage = self.get_message_json(&url, "Chat.Read").await?;
            let original_sender_id = original
                .from
                .as_ref()
                .and_then(|from| from.user.as_ref())
                .and_then(|user| user.id.as_deref());
            if original.deleted_date_time.is_some() || original_sender_id != sender_id.as_deref() {
                return Err(AppError::new(
                    "message_not_editable",
                    "Só é possível editar uma mensagem própria que ainda esteja disponível.",
                ));
            }
            if original
                .attachments
                .as_ref()
                .is_some_and(|items| !items.is_empty())
                || original
                    .mentions
                    .as_ref()
                    .is_some_and(|items| !items.is_empty())
            {
                return Err(AppError::new(
                    "message_not_editable",
                    "Mensagens com anexos ou menções não podem ser editadas nesta versão.",
                ));
            }
            let original_body = original.body.as_ref().ok_or_else(|| {
                AppError::new(
                    "message_not_editable",
                    "Esta mensagem não contém um corpo de texto que possa ser editado.",
                )
            })?;
            if !original_body.is_plain_text_editable() {
                return Err(AppError::new(
                    "message_not_editable",
                    "Mensagens com imagens, links ou conteúdo avançado não podem ser editadas nesta versão.",
                ));
            }
            if original_body.text() != expected_body {
                return Err(AppError::new(
                    "message_changed",
                    "A mensagem foi alterada no Teams desde o último carregamento. Atualize o chat e tente novamente.",
                ));
            }
            let payload = serde_json::json!({ "body": { "contentType": "text", "content": body } });
            let mut request = Request::with_body(Method::Patch, url, payload);
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            self.mutate_message(request).await
        })
    }

    fn set_message_important(
        &self,
        message: Message,
        important: bool,
    ) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            let chat_id = message.chat_id.clone();
            let message_id = message.id.clone();
            let url = graph_url(&["chats", &chat_id, "messages", &message_id])?;
            let original: GraphMessage = self.get_message_json(&url, "Chat.Read").await?;
            let sender_id = original
                .from
                .as_ref()
                .and_then(|from| from.user.as_ref())
                .and_then(|user| user.id.as_deref());
            if original.deleted_date_time.is_some()
                || !sender_id.is_some_and(|id| {
                    message
                        .sender_id
                        .as_deref()
                        .is_some_and(|expected| same_user(id, expected))
                })
            {
                return Err(AppError::new(
                    "message_not_editable",
                    "Só é possível alterar a importância de uma mensagem própria ainda disponível.",
                ));
            }
            let original_importance = original.importance.as_deref().unwrap_or("normal");
            let expected_importance = if message.is_urgent {
                "urgent"
            } else if message.is_important {
                "high"
            } else {
                "normal"
            };
            if !original_importance.eq_ignore_ascii_case(expected_importance) {
                return Err(AppError::new(
                    "message_changed",
                    "A importância desta mensagem mudou no Teams. Atualize o chat e tente novamente.",
                ));
            }

            let new_importance = if important { "high" } else { "normal" };
            let mut request = Request::with_body(
                Method::Patch,
                url.clone(),
                json!({ "importance": new_importance }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            self.mutate_message(request).await?;

            let confirmed: GraphMessage = self.get_message_json(&url, "Chat.Read").await?;
            if confirmed.id != message_id
                || !confirmed
                    .importance
                    .as_deref()
                    .unwrap_or("normal")
                    .eq_ignore_ascii_case(new_importance)
            {
                return Err(AppError::new(
                    "message_importance_confirmation_missing",
                    "O Graph aceitou a alteração, mas não confirmou a importância solicitada.",
                ));
            }
            Ok(confirmed.into_domain(&chat_id, message.sender_id.as_deref().unwrap_or_default()))
        })
    }

    fn delete_message(
        &self,
        user_id: String,
        chat_id: String,
        message_id: String,
    ) -> RemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&[
                "users",
                &user_id,
                "chats",
                &chat_id,
                "messages",
                &message_id,
                "softDelete",
            ])?;
            self.mutate_message(Request {
                method: Method::Post,
                ..Request::get(url)
            })
            .await
        })
    }

    fn restore_message(
        &self,
        user_id: String,
        chat_id: String,
        message_id: String,
    ) -> RemoteFuture<'_, Message> {
        Box::pin(async move {
            let restore_url = graph_url(&[
                "users",
                &user_id,
                "chats",
                &chat_id,
                "messages",
                &message_id,
                "undoSoftDelete",
            ])?;
            self.mutate_message(Request {
                method: Method::Post,
                ..Request::get(restore_url)
            })
            .await?;
            let message_url = graph_url(&["chats", &chat_id, "messages", &message_id])?;
            let restored: GraphMessage = self.get_message_json(&message_url, "Chat.Read").await?;
            let restored = restored.into_domain(&chat_id, &user_id);
            if restored.delivery_state == "deleted" {
                return Err(AppError::new(
                    "message_restore_unconfirmed",
                    "O Teams não confirmou a restauração da mensagem.",
                ));
            }
            Ok(restored)
        })
    }

    fn hosted_image(
        &self,
        chat_id: String,
        message_id: String,
        hosted_id: String,
    ) -> RemoteFuture<'_, Vec<u8>> {
        Box::pin(async move {
            let url = graph_url(&[
                "chats",
                &chat_id,
                "messages",
                &message_id,
                "hostedContents",
                &hosted_id,
                "$value",
            ])?;
            if let Some(media_url) = chatsvc::hosted_content_image_url(&url) {
                if let Ok((bytes, _)) =
                    download_teams_message_image(&self.auth, &self.chat_service, &media_url).await
                {
                    return Ok(bytes);
                }
            }
            let response = self
                .request(
                    Request::binary_get(url).with_max_bytes(MAX_MESSAGE_IMAGE_BYTES as u64),
                    "Chat.Read",
                )
                .await?;
            let binary: GraphBinaryBody = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "chat_image_invalid",
                    "O Graph retornou dados de imagem inválidos.",
                )
            })?;
            let bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                binary.base64.as_bytes(),
            )
            .map_err(|_| {
                AppError::new(
                    "chat_image_invalid",
                    "A imagem da mensagem retornou dados inválidos.",
                )
            })?;
            let supported_type = matches!(
                binary.content_type.as_deref(),
                Some("image/png" | "image/jpeg" | "image/gif" | "image/webp")
            );
            if !supported_type
                || bytes.is_empty()
                || bytes.len() > MAX_MESSAGE_IMAGE_BYTES
                || !is_supported_image(&bytes)
            {
                return Err(AppError::new(
                    "chat_image_invalid",
                    "A imagem da mensagem está vazia, é muito grande ou usa um formato não suportado.",
                ));
            }
            Ok(bytes)
        })
    }

    fn teams_image(&self, chat_id: String, url: String) -> RemoteFuture<'_, (Vec<u8>, String)> {
        Box::pin(async move {
            if let Some((source_chat_id, source_message_id, hosted_id)) =
                message_content::graph_hosted_image_reference(&url)
            {
                if source_chat_id != chat_id {
                    return Err(AppError::new(
                        "chat_image_invalid",
                        "A imagem hospedada aponta para outra conversa.",
                    ));
                }
                let bytes = self
                    .hosted_image(source_chat_id, source_message_id, hosted_id)
                    .await?;
                let content_type = detected_image_type(&bytes).ok_or_else(|| {
                    AppError::new(
                        "chat_image_invalid",
                        "O Graph retornou uma imagem inválida.",
                    )
                })?;
                return Ok((bytes, content_type.to_string()));
            }
            let allowed_teams_source = matches!(
                message_content::classify_image_source(&url),
                Some(crate::domain::message_content::ImageSource::Teams { .. })
            ) || chatsvc::is_ams_image_url(&url)
                || chatsvc::is_link_image_url(&url);
            if !allowed_teams_source {
                return Err(AppError::new(
                    "chat_image_invalid",
                    "O endereço da imagem não pertence a um serviço Teams permitido.",
                ));
            }
            download_teams_message_image(&self.auth, &self.chat_service, &url).await
        })
    }
}

async fn download_teams_message_image(
    auth: &AuthService,
    chat_service: &chat_service::ChatServiceClient,
    url: &str,
) -> Result<(Vec<u8>, String), AppError> {
    let image = if chatsvc::is_ams_image_url(url) || chatsvc::is_link_image_url(url) {
        chat_service.download_teams_message_image(url).await?
    } else if message_content::is_teams_cdn_image_url(url) {
        let session = auth.session().await?;
        download_teams_cdn_image(&session, url).await?
    } else {
        return Err(AppError::new(
            "chat_image_invalid",
            "O endereço da imagem não pertence a um serviço de mídia do Teams.",
        ));
    };
    if image.bytes.is_empty()
        || image.bytes.len() > MAX_MESSAGE_IMAGE_BYTES
        || detected_image_type(&image.bytes) != Some(image.content_type.as_str())
    {
        return Err(AppError::new(
            "chat_image_invalid",
            "A imagem do Teams está vazia, excede 8 MB ou tem um formato não suportado.",
        ));
    }
    Ok((image.bytes, image.content_type))
}

async fn download_teams_cdn_image(
    session: &session::Session,
    url: &str,
) -> Result<chatsvc::LinkImage, AppError> {
    // This source is a public, no-auth static asset. The ChatSvc scope only lets
    // the existing session bridge run inside the managed Teams page; the
    // anonymous request does not attach that token to the CDN request.
    let response = session
        .send(
            teams_cdn_image_request(url),
            &Scope::new(super::CHAT_SERVICE_RESOURCE, super::CHAT_SERVICE_SCOPE),
        )
        .await
        .map_err(crate::infrastructure::security::auth_service::map_teams_session_error)?;
    if response.status == 413 {
        return Err(AppError::new(
            "chat_image_invalid",
            "A imagem do Teams excede o limite de 8 MB.",
        ));
    }
    if !(200..300).contains(&response.status) {
        return Err(AppError::new(
            "chat_image_unavailable",
            "O CDN público do Teams não conseguiu carregar esta imagem.",
        ));
    }
    use base64::Engine as _;
    let binary: GraphBinaryBody = serde_json::from_value(response.body).map_err(|_| {
        AppError::new(
            "chat_image_invalid",
            "O CDN do Teams retornou dados de imagem inválidos.",
        )
    })?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(binary.base64.as_bytes())
        .map_err(|_| {
            AppError::new(
                "chat_image_invalid",
                "O CDN do Teams retornou dados de imagem inválidos.",
            )
        })?;
    Ok(chatsvc::LinkImage {
        bytes,
        content_type: binary.content_type.unwrap_or_default(),
    })
}

fn teams_cdn_image_request(url: &str) -> Request {
    Request::anonymous_binary_get(url.to_owned(), Vec::new())
        .with_max_bytes(MAX_MESSAGE_IMAGE_BYTES as u64)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphBinaryBody {
    base64: String,
    content_type: Option<String>,
}

fn is_supported_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.get(0..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
}

fn resolve_hosted_image_ids(blocks: &mut [MessageBlock], hosted_contents: &[GraphHostedContent]) {
    use crate::domain::message_content::ImageSource;

    for block in blocks {
        match block {
            MessageBlock::Image {
                source: ImageSource::Hosted { id },
                ..
            } => {
                if let Some(hosted) = hosted_contents
                    .iter()
                    .find(|item| item.temporary_id.as_deref() == Some(id.as_str()))
                {
                    *id = hosted.id.clone();
                }
            }
            MessageBlock::List { items, .. } => {
                for item in items {
                    resolve_hosted_image_ids(&mut item.blocks, hosted_contents);
                }
            }
            _ => {}
        }
    }
}

impl GraphMessage {
    fn into_domain(self, chat_id: &str, current_user_id: &str) -> Message {
        let reactions = aggregate_reactions(
            self.reactions.unwrap_or_default(),
            current_user_id,
            chat_id,
            &self.id,
        );
        let sender = self.from.and_then(|from| from.user);
        let sender_id = sender.as_ref().and_then(|user| user.id.clone());
        let sender_name = sender
            .and_then(|user| user.display_name)
            .unwrap_or_else(|| "Microsoft Teams".to_string());
        let body_text = self
            .body
            .as_ref()
            .and_then(|body| body.content.as_deref())
            .unwrap_or_default();
        let mut content = if self.deleted_date_time.is_some() {
            MessageContent::default()
        } else {
            let attachments = self.attachments.clone().unwrap_or_default();
            let mentions = self.mentions.unwrap_or_default();
            if self
                .body
                .as_ref()
                .is_some_and(|body| body.content_type.as_deref() == Some("text"))
            {
                message_content::parse_message_text(body_text.to_owned(), attachments, mentions)
            } else {
                message_content::parse_message_content(body_text, attachments, mentions)
            }
        };
        if is_graph_system_message(self.message_type.as_deref()) {
            if let Some(detail) = self.event_detail.clone() {
                content.meeting_event = Some(serde_json::json!({
                    "kind": graph_event_kind(&detail),
                    "detail": detail,
                }));
            }
        }
        resolve_hosted_image_ids(&mut content.blocks, &self.hosted_contents);
        let body = if self.deleted_date_time.is_some() {
            DELETED_MESSAGE_LABEL.to_string()
        } else if self
            .message_type
            .as_deref()
            .is_some_and(|kind| kind != "message")
        {
            graph_system_event_text(self.event_detail.as_ref())
        } else {
            self.body.as_ref().map(GraphBody::text).unwrap_or_default()
        };
        let modified_at = self
            .last_modified_date_time
            .as_deref()
            .map(normalize_timestamp);
        let created_at = self
            .created_date_time
            .or(self.last_modified_date_time)
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
        let is_system = self
            .message_type
            .as_deref()
            .is_some_and(|kind| kind != "message");
        let sender_name = if is_system {
            graph_system_event_actor(self.event_detail.as_ref())
                .or_else(|| {
                    let name = sender_name.trim();
                    (!name.is_empty() && !name.eq_ignore_ascii_case("Microsoft Teams"))
                        .then(|| name.to_owned())
                })
                .unwrap_or_default()
        } else {
            sender_name
        };
        let is_important = matches!(self.importance.as_deref(), Some("high" | "urgent"));
        Message {
            id: self.id,
            chat_id: chat_id.to_string(),
            is_mine: sender_id
                .as_deref()
                .is_some_and(|id| same_user(id, current_user_id)),
            sender_id,
            sender_name,
            body,
            created_at: normalize_timestamp(&created_at),
            delivery_state: if self.deleted_date_time.is_some() {
                "deleted"
            } else if is_system {
                "system"
            } else {
                "sent"
            }
            .to_string(),
            is_important,
            is_urgent: self.importance.as_deref() == Some("urgent"),
            reactions,
            content,
            modified_at,
        }
    }
}

fn is_graph_system_message(message_type: Option<&str>) -> bool {
    message_type.is_some_and(|kind| kind != "message")
}

fn enrich_graph_event_names(
    detail: &mut serde_json::Value,
    names: &std::collections::HashMap<String, String>,
) {
    let initiator_id = detail
        .pointer("/initiator/user/id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    if let Some(id) = initiator_id
        && let Some(name) = graph_event_resolved_name(names, &id)
        && detail
            .pointer("/initiator/user/displayName")
            .and_then(serde_json::Value::as_str)
            .is_none_or(|display_name| display_name.trim().is_empty())
        && let Some(initiator) = detail.pointer_mut("/initiator/user")
        && let Some(initiator) = initiator.as_object_mut()
    {
        initiator.insert("displayName".to_owned(), serde_json::json!(name));
    }

    if let Some(members) = detail
        .get_mut("members")
        .and_then(serde_json::Value::as_array_mut)
    {
        for member in members {
            let id = member
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            let Some(id) = id else { continue };
            if member
                .get("displayName")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|display_name| !display_name.trim().is_empty())
            {
                continue;
            }
            if let Some(name) = graph_event_resolved_name(names, &id)
                && let Some(member) = member.as_object_mut()
            {
                member.insert("displayName".to_owned(), serde_json::json!(name));
            }
        }
    }
}

fn graph_event_resolved_name<'a>(
    names: &'a std::collections::HashMap<String, String>,
    user_id: &str,
) -> Option<&'a String> {
    names.get(&graph_normalize_event_user_id(user_id))
}

fn graph_normalize_event_user_id(user_id: &str) -> String {
    let id = user_id.trim().rsplit(':').next().unwrap_or(user_id.trim());
    uuid::Uuid::parse_str(id)
        .map(|uuid| uuid.to_string())
        .unwrap_or_else(|_| id.to_ascii_lowercase())
}

fn graph_system_event_people(people: &[String]) -> String {
    match people {
        [] => "um participante".to_owned(),
        [one] => one.clone(),
        [first, second] => format!("{first} e {second}"),
        [first, rest @ ..] => format!("{first} e mais {}", rest.len()),
    }
}

fn graph_event_kind(detail: &serde_json::Value) -> &'static str {
    match detail
        .get("@odata.type")
        .and_then(serde_json::Value::as_str)
    {
        Some("#microsoft.graph.callRecordingEventMessageDetail") => "recording",
        Some("#microsoft.graph.callTranscriptEventMessageDetail") => "transcript",
        Some(
            "#microsoft.graph.callStartedEventMessageDetail"
            | "#microsoft.graph.callEndedEventMessageDetail",
        ) => "call",
        Some("#microsoft.graph.membersAddedEventMessageDetail") => "membersAdded",
        Some(
            "#microsoft.graph.membersDeletedEventMessageDetail"
            | "#microsoft.graph.membersLeftEventMessageDetail",
        ) => "membersChanged",
        Some("#microsoft.graph.chatRenamedEventMessageDetail") => "renamed",
        _ => "activity",
    }
}

fn graph_system_event_actor(detail: Option<&serde_json::Value>) -> Option<String> {
    detail?
        .pointer("/initiator/user/displayName")
        .or_else(|| detail?.pointer("/initiator/application/displayName"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn graph_system_event_text(detail: Option<&serde_json::Value>) -> String {
    let Some(detail) = detail else {
        return "Atividade do chat.".to_owned();
    };
    let kind = detail
        .get("@odata.type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let actor = detail
        .pointer("/initiator/user/displayName")
        .or_else(|| detail.pointer("/initiator/application/displayName"))
        .and_then(serde_json::Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or("Alguém");
    let members: Vec<&str> = detail
        .get("members")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|member| {
            member
                .get("displayName")
                .and_then(serde_json::Value::as_str)
        })
        .filter(|name| !name.is_empty())
        .collect();
    let people = match members.as_slice() {
        [] => "um participante".to_owned(),
        [one] => (*one).to_owned(),
        [first, second] => format!("{first} e {second}"),
        [first, rest @ ..] => format!("{first} e mais {}", rest.len()),
    };
    match kind {
        "#microsoft.graph.membersAddedEventMessageDetail" => {
            let all_history = detail
                .get("visibleHistoryStartDateTime")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|date| date.starts_with("0001-01-01"));
            if all_history {
                format!(
                    "{actor} adicionou {people} ao chat e compartilhou todo o histórico de chats."
                )
            } else {
                format!("{actor} adicionou {people} ao chat.")
            }
        }
        "#microsoft.graph.membersDeletedEventMessageDetail" => {
            format!("{actor} removeu {people} do chat.")
        }
        "#microsoft.graph.membersLeftEventMessageDetail" => format!("{people} saiu do chat."),
        "#microsoft.graph.chatRenamedEventMessageDetail" => detail
            .get("chatDisplayName")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.is_empty())
            .map(|name| format!("{actor} alterou o nome do grupo para {name}."))
            .unwrap_or_else(|| format!("{actor} removeu o nome do grupo.")),
        "#microsoft.graph.callStartedEventMessageDetail" => "Chamada iniciada.".to_owned(),
        "#microsoft.graph.callEndedEventMessageDetail" => "Chamada encerrada.".to_owned(),
        "#microsoft.graph.callRecordingEventMessageDetail" => {
            "Gravação da chamada atualizada.".to_owned()
        }
        "#microsoft.graph.callTranscriptEventMessageDetail" => {
            "Transcrição da chamada disponível.".to_owned()
        }
        _ => "Atividade do chat.".to_owned(),
    }
}

fn aggregate_reactions(
    reactions: Vec<GraphMessageReaction>,
    current_user_id: &str,
    chat_id: &str,
    message_id: &str,
) -> Vec<MessageReaction> {
    aggregate_reactions_with(reactions, current_user_id, |url| {
        message_content::hosted_content_id_for_message(url, chat_id, message_id)
    })
}

pub(super) fn aggregate_channel_reactions(
    reactions: Vec<GraphMessageReaction>,
    current_user_id: &str,
    team_id: &str,
    channel_id: &str,
    parent_message_id: Option<&str>,
    message_id: &str,
) -> Vec<MessageReaction> {
    aggregate_reactions_with(reactions, current_user_id, |url| {
        message_content::hosted_content_id_for_channel_message(
            url,
            team_id,
            channel_id,
            parent_message_id,
            message_id,
        )
    })
}

fn aggregate_reactions_with(
    reactions: Vec<GraphMessageReaction>,
    current_user_id: &str,
    mut hosted_content_id: impl FnMut(&str) -> Option<String>,
) -> Vec<MessageReaction> {
    // Preserve the first occurrence order supplied by Graph instead of sorting
    // reaction types alphabetically. Existing group positions then remain stable
    // as participant counts change.
    let mut grouped = Vec::<(
        String,
        (
            Option<String>,
            Option<String>,
            Vec<crate::domain::message::ReactionPerson>,
        ),
    )>::new();
    let mut group_positions = std::collections::HashMap::<String, usize>::new();
    for reaction in reactions {
        let Some(reaction_type) = reaction.reaction_type else {
            continue;
        };
        let (reaction_type, custom_content_id) = if reaction_type.eq_ignore_ascii_case("custom") {
            let Some(id) = reaction
                .reaction_content_url
                .as_deref()
                .and_then(&mut hosted_content_id)
            else {
                continue;
            };
            (format!("custom:{id}"), Some(id))
        } else {
            (reaction_unicode(&reaction_type).to_string(), None)
        };
        let user = reaction.user.and_then(|identity| identity.user);
        let user_id = user.as_ref().and_then(|user| user.id.as_deref());
        let Some(user_id) = user_id.filter(|id| !id.trim().is_empty()) else {
            continue;
        };
        let group_index = *group_positions
            .entry(reaction_type.clone())
            .or_insert_with(|| {
                grouped.push((
                    reaction_type.clone(),
                    (custom_content_id, reaction.display_name.clone(), Vec::new()),
                ));
                grouped.len() - 1
            });
        let group = &mut grouped[group_index].1;
        let people = &mut group.2;
        if !people.iter().any(|person| same_user(&person.id, user_id)) {
            people.push(crate::domain::message::ReactionPerson {
                id: user_id.to_owned(),
                display_name: user.and_then(|user| user.display_name),
                reacted_at: reaction
                    .created_date_time
                    .as_deref()
                    .map(normalize_timestamp),
            });
        }
    }
    grouped
        .into_iter()
        .map(
            |(reaction_type, (custom_content_id, display_name, people))| MessageReaction {
                reaction_type,
                count: people.len().min(u32::MAX as usize) as u32,
                is_mine: people
                    .iter()
                    .any(|person| same_user(&person.id, current_user_id)),
                custom_content_id,
                display_name,
                people,
            },
        )
        .collect()
}

#[cfg(test)]
mod message_tests {
    use super::*;

    #[test]
    fn teams_cdn_images_use_anonymous_bounded_requests() {
        let request = teams_cdn_image_request(
            "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/a/b.gif",
        );
        assert!(request.anonymous);
        assert!(request.binary);
        assert!(request.headers.is_empty());
        assert_eq!(request.max_bytes, Some(MAX_MESSAGE_IMAGE_BYTES as u64));
    }

    #[test]
    fn pinned_message_pages_are_bound_to_the_same_graph_collection() {
        let chat_id = "19:chat-id@thread.v2";
        let resource = ["chats", chat_id, "pinnedMessages"];
        let next_page = format!("{GRAPH_ROOT}/chats/{chat_id}/pinnedMessages?$skiptoken=opaque");
        assert!(validate_graph_collection_cursor(&next_page, &resource).is_ok());

        let other_chat =
            format!("{GRAPH_ROOT}/chats/19:other@thread.v2/pinnedMessages?$skiptoken=opaque");
        assert!(validate_graph_collection_cursor(&other_chat, &resource).is_err());
        assert!(validate_graph_collection_cursor(
            "https://example.invalid/chats/19:chat-id@thread.v2/pinnedMessages?$skiptoken=opaque",
            &resource,
        ).is_err());

        let response: ODataPage<GraphPinnedChatMessageInfo> = serde_json::from_value(json!({
            "value": [{ "id": "message-id" }]
        }))
        .expect("documented pinned message id parses");
        assert_eq!(response.value[0].id, "message-id");
        assert!(response.next_link.is_none());
    }

    #[test]
    fn reaction_aggregation_is_grouped_deduplicated_and_marks_self() {
        let reaction = |id: &str, display_name: &str| GraphMessageReaction {
            reaction_type: Some("like".into()),
            display_name: None,
            reaction_content_url: None,
            user: Some(GraphReactionIdentitySet {
                user: Some(GraphUserFrom {
                    id: Some(id.into()),
                    display_name: Some(display_name.into()),
                }),
            }),
            created_date_time: Some("2026-11-18T12:00:00Z".into()),
        };
        let grouped = aggregate_reactions(
            vec![
                reaction("self", "Neverson"),
                reaction("8:orgid:other", "Ana"),
                reaction("other", "Ana"),
            ],
            "self",
            "19:chat-test@thread.v2",
            "1700000000000",
        );
        assert_eq!(grouped.len(), 1);
        assert_eq!(grouped[0].reaction_type, "👍");
        assert_eq!(grouped[0].count, 2);
        assert!(grouped[0].is_mine);
        assert_eq!(grouped[0].people.len(), 2);
    }

    #[test]
    fn reaction_aggregation_preserves_first_seen_type_order() {
        let reaction = |reaction_type: &str, id: &str| GraphMessageReaction {
            reaction_type: Some(reaction_type.into()),
            display_name: None,
            reaction_content_url: None,
            user: Some(GraphReactionIdentitySet {
                user: Some(GraphUserFrom {
                    id: Some(id.into()),
                    display_name: None,
                }),
            }),
            created_date_time: None,
        };
        let grouped = aggregate_reactions(
            vec![
                reaction("heart", "a"),
                reaction("like", "b"),
                reaction("heart", "c"),
                reaction("laugh", "d"),
            ],
            "self",
            "19:chat-test@thread.v2",
            "1700000000001",
        );
        assert_eq!(
            grouped
                .iter()
                .map(|reaction| reaction.reaction_type.as_str())
                .collect::<Vec<_>>(),
            vec!["❤️", "👍", "😂"],
        );
        assert_eq!(grouped[0].count, 2);
    }
}

fn chat_messages_url(chat_id: &str) -> Result<String, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/chats/"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .pop_if_empty()
        .push(chat_id)
        .push("messages");
    Ok(url.to_string())
}

fn chat_members_url(chat_id: &str) -> Result<String, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/chats/"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .pop_if_empty()
        .push(chat_id)
        .push("members");
    Ok(url.to_string())
}

fn graph_chat_list_url() -> Result<String, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/me/chats"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.query_pairs_mut()
        .append_pair("$top", &GRAPH_PAGE_SIZE.to_string())
        .append_pair("$expand", "members,lastMessagePreview")
        .append_pair("$orderby", "lastMessagePreview/createdDateTime desc");
    Ok(url.to_string())
}

fn graph_chat_unread_list_url() -> Result<String, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/me/chats"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.query_pairs_mut()
        .append_pair("$top", &GRAPH_PAGE_SIZE.to_string())
        .append_pair("$expand", "lastMessagePreview")
        .append_pair("$orderby", "lastMessagePreview/createdDateTime desc");
    Ok(url.to_string())
}

fn user_binding_url(user_id_or_upn: &str) -> Result<String, AppError> {
    if user_id_or_upn.is_empty()
        || user_id_or_upn.len() > 256
        || user_id_or_upn.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '\'' | '"' | '/' | '\\' | '?' | '&' | '=')
        })
    {
        return Err(AppError::new(
            "invalid_chat_recipient",
            "O endereço de um participante está inválido.",
        ));
    }
    graph_url(&[&format!("users('{user_id_or_upn}')")])
}

fn graph_url(segments: &[&str]) -> Result<String, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .pop_if_empty()
        .extend(segments.iter().copied());
    Ok(url.to_string())
}

fn directory_search_url(query: &str) -> Result<String, AppError> {
    let escaped = query.replace('\\', "\\\\").replace('"', "\\\"");
    let search = format!("\"displayName:{escaped}\" OR \"mail:{escaped}\"");
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/users"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.query_pairs_mut()
        .append_pair("$search", &search)
        .append_pair("$count", "true")
        .append_pair("$orderby", "displayName")
        .append_pair("$top", &DIRECTORY_SEARCH_LIMIT.to_string())
        .append_pair("$select", "id,displayName,mail,userPrincipalName");
    validate_graph_url(url.as_str())?;
    Ok(url.to_string())
}

fn validate_graph_url(value: &str) -> Result<(), AppError> {
    let parsed = Url::parse(value)
        .map_err(|_| AppError::new("graph_cursor", "O cursor de paginação está inválido."))?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("graph.microsoft.com")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !parsed.path().starts_with("/v1.0/")
    {
        return Err(AppError::new(
            "graph_cursor",
            "O cursor Graph não pertence ao endpoint esperado.",
        ));
    }
    Ok(())
}

fn is_standalone_http_url(value: &str) -> bool {
    Url::parse(value.trim()).is_ok_and(|parsed| {
        matches!(parsed.scheme(), "http" | "https")
            && parsed.host_str().is_some()
            && parsed.username().is_empty()
            && parsed.password().is_none()
    })
}

fn validate_graph_collection_cursor(value: &str, resource: &[&str]) -> Result<(), AppError> {
    validate_graph_url(value)?;
    let actual = Url::parse(value)
        .map_err(|_| AppError::new("graph_cursor", "O cursor de paginação está inválido."))?;
    let expected = Url::parse(&graph_url(resource)?)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    if actual.path() != expected.path() {
        return Err(AppError::new(
            "graph_cursor",
            "O cursor não pertence às guias desta conversa.",
        ));
    }
    Ok(())
}

fn validate_graph_chat_cursor(value: &str, current_user_id: &str) -> Result<(), AppError> {
    validate_graph_url(value).map_err(|_| {
        AppError::new(
            "teams_chat_cursor",
            "O cursor da lista Graph de conversas é inválido.",
        )
    })?;
    let parsed = Url::parse(value).map_err(|_| {
        AppError::new(
            "teams_chat_cursor",
            "O cursor da lista Graph de conversas é inválido.",
        )
    })?;
    let standard_route = matches!(parsed.path(), "/v1.0/me/chats" | "/v1.0/chats");
    let user_route = parsed
        .path_segments()
        .map(|segments| segments.collect::<Vec<_>>())
        .is_some_and(|segments| {
            if segments.len() != 4
                || segments[0] != "v1.0"
                || segments[1] != "users"
                || segments[3] != "chats"
            {
                return false;
            }
            current_user_id.is_empty() || segments[2].eq_ignore_ascii_case(current_user_id)
        });
    let odata_user_route = parsed
        .path_segments()
        .map(|segments| segments.collect::<Vec<_>>())
        .is_some_and(|segments| {
            if segments.len() != 3 || segments[0] != "v1.0" || segments[2] != "chats" {
                return false;
            }
            let Some(user_id) = segments[1]
                .strip_prefix("users('")
                .and_then(|value| value.strip_suffix("')"))
            else {
                return false;
            };
            current_user_id.is_empty() || user_id.eq_ignore_ascii_case(current_user_id)
        });
    if !standard_route && !user_route && !odata_user_route {
        return Err(AppError::new(
            "teams_chat_cursor",
            "O cursor não pertence à lista Graph de conversas.",
        ));
    }
    Ok(())
}

fn validate_graph_message_cursor(value: &str, chat_id: &str) -> Result<(), AppError> {
    validate_graph_url(value).map_err(|_| {
        AppError::new(
            "teams_message_cursor",
            "O cursor do histórico Graph desta conversa é inválido.",
        )
    })?;
    let parsed = Url::parse(value).map_err(|_| {
        AppError::new(
            "teams_message_cursor",
            "O cursor do histórico Graph desta conversa é inválido.",
        )
    })?;
    let expected = Url::parse(&chat_messages_url(chat_id)?)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    if parsed.path() != expected.path() {
        return Err(AppError::new(
            "teams_message_cursor",
            "O cursor do histórico Graph não pertence a esta conversa.",
        ));
    }
    Ok(())
}

pub(super) fn normalize_timestamp(value: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|date| {
            date.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
        .unwrap_or_else(|_| value.to_string())
}

fn compare_graph_timestamps(left: &str, right: &str) -> Option<bool> {
    let left = chrono::DateTime::parse_from_rfc3339(left).ok()?;
    let right = chrono::DateTime::parse_from_rfc3339(right).ok()?;
    Some(left > right)
}
