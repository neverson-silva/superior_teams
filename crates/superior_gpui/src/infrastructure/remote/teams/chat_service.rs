use super::*;
use futures_util::{StreamExt, stream};

impl StartupData {
    /// Fetches the same short Teams profile used by the Tauri client for
    /// mentions and profile cards. Keep this in the Qt-owned transport layer;
    /// the UI must never fill directory fields from demo fixtures.
    pub async fn chat_user_profile(
        &self,
        user_id: &str,
    ) -> Result<crate::domain::user::ChatUserProfile, AppError> {
        let user_id = normalize_chat_profile_id(user_id).ok_or_else(|| {
            AppError::new(
                "account_identity_missing",
                "O identificador do usuário é inválido.",
            )
        })?;
        self.chat_service_profiles(vec![user_id.clone()])
            .await?
            .remove(&user_id)
            .ok_or_else(|| {
                AppError::new(
                    "teams_profile_unavailable",
                    "O Teams não retornou as informações desse perfil.",
                )
            })
    }

    pub(super) async fn chat_service_profile_names(
        &self,
        ids: Vec<String>,
    ) -> HashMap<String, String> {
        self.chat_service_profiles(ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(id, profile)| profile.display_name.map(|name| (id, name)))
            .collect()
    }

    pub(super) async fn chat_service_profiles(
        &self,
        mut ids: Vec<String>,
    ) -> Result<HashMap<String, crate::domain::user::ChatUserProfile>, AppError> {
        ids = ids
            .into_iter()
            .filter_map(|id| normalize_chat_profile_id(&id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut token = self
            .auth
            .access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
            .await
            .map_err(super::auth_app_error)?;
        let mut profiles = HashMap::new();
        for chunk in ids.chunks(100) {
            let mris = chunk
                .iter()
                .map(|id| {
                    if id.starts_with("28:") {
                        id.clone()
                    } else {
                        format!("8:orgid:{id}")
                    }
                })
                .collect::<Vec<_>>();
            let send_request = |token: &str| {
                self.http
                    .post(CHAT_SERVICE_PROFILE_URL)
                    .bearer_auth(token)
                    .header("Origin", CHAT_SERVICE_ORIGIN)
                    .header("Accept", "application/json")
                    .json(&mris)
            };
            let response = match send_request(&token).send().await {
                Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
                    let refreshed = self
                        .auth
                        .refresh_access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
                        .await
                        .map_err(super::auth_app_error)?;
                    token = refreshed;
                    match send_request(&token).send().await {
                        Ok(response) => response,
                        Err(_) => {
                            return Err(AppError::new(
                                "teams_profile_unavailable",
                                "Não foi possível carregar as informações do perfil pelo Teams.",
                            ));
                        }
                    }
                }
                Ok(response) => response,
                Err(_) => {
                    return Err(AppError::new(
                        "teams_profile_unavailable",
                        "Não foi possível carregar as informações do perfil pelo Teams.",
                    ));
                }
            };
            if !response.status().is_success() {
                return Err(AppError::new(
                    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
                        "auth_required"
                    } else {
                        "teams_profile_unavailable"
                    },
                    "Não foi possível carregar as informações do perfil pelo Teams.",
                ));
            }
            let body = response.json::<Value>().await.map_err(|_| {
                AppError::new(
                    "teams_profile_unavailable",
                    "O Teams retornou informações de perfil inválidas.",
                )
            })?;
            profiles.extend(parse_chat_service_profiles(&body));
        }
        Ok(profiles)
    }

    pub(super) async fn fill_chat_service_conversation_names(
        &self,
        conversations: &mut [Conversation],
    ) {
        let mut ids = conversations
            .iter()
            .flat_map(|chat| chat.avatar_members.iter())
            .filter(|member| member.display_name.is_none())
            .map(|member| member.user_id.to_ascii_lowercase())
            .filter(|id| normalize_chat_profile_id(id).is_some())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        let names = if ids.is_empty() {
            HashMap::new()
        } else {
            self.chat_service_profile_names(ids).await
        };
        for chat in conversations {
            for member in &mut chat.avatar_members {
                if member.display_name.is_none() {
                    member.display_name = names.get(&member.user_id.to_ascii_lowercase()).cloned();
                }
            }
            if chat.chat_type == "oneOnOne"
                && let Some(name) = chat
                    .avatar_members
                    .first()
                    .and_then(|member| member.display_name.as_ref())
                    .filter(|name| !name.trim().is_empty())
            {
                chat.title.clone_from(name);
            } else if chat.chat_type != "oneOnOne" && chat.title.trim().is_empty() {
                // Group chats can arrive before ChatSvc has resolved member
                // display names. The initial mapper then has no names to use
                // as the title. Rebuild it after profile hydration, matching
                // the participant-name title used by the chat catalog.
                let names = chat
                    .avatar_members
                    .iter()
                    .filter_map(|member| member.display_name.as_deref())
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .take(3)
                    .collect::<Vec<_>>();
                chat.title = if names.is_empty() {
                    "⟪i18n:chat-list.groupChat⟫".into()
                } else {
                    names.join(", ")
                };
            }
        }
    }

    pub(super) async fn list_chat_service_page(
        &self,
        current_user_id: &str,
        cursor: Option<&str>,
        enrich: bool,
    ) -> Result<RemoteChatPage, AppError> {
        let url = match cursor.and_then(|value| value.strip_prefix(CHAT_LIST_CURSOR_PREFIX)) {
            Some(value) => normalize_chat_service_catalog_url(value, CHAT_SERVICE_ROOT)?,
            None => {
                let mut url = Url::parse(CHAT_SERVICE_ROOT).map_err(|_| {
                    AppError::new("teams_chat_url", "O endereço do Teams é inválido.")
                })?;
                url.query_pairs_mut()
                    .append_pair("view", "msnp24Equivalent")
                    .append_pair("pageSize", &CHAT_PAGE_SIZE.to_string());
                url.to_string()
            }
        };
        let body = self
            .get_chat_service_json(url.as_str(), "carregar conversas")
            .await?;
        let records = body["conversations"].as_array().ok_or_else(|| {
            AppError::new(
                "teams_chat_response",
                "O serviço de conversas do Teams retornou uma lista inválida.",
            )
        })?;
        // ChatSvc conversation IDs carry the Teams identity used by its member
        // roster. Graph's `/me` ID is not guaranteed to be the same identifier
        // in this service. The Tauri client resolves the unique account ID from
        // the direct-chat ID pairs before filtering participants; without that
        // step a one-to-one row can retain the signed-in user as its peer.
        let display_user_id =
            display_user_from_chats(records.iter().filter_map(|chat| chat["id"].as_str()));
        let chat_service_user_id = display_user_id.as_deref().unwrap_or(current_user_id);
        let mut conversations = records
            .iter()
            .enumerate()
            .filter_map(|(index, record)| {
                map_chat_service_conversation(record, chat_service_user_id, index)
            })
            .collect::<Vec<_>>();
        if enrich {
            if cursor.is_none() {
                self.fill_recent_meeting_previews(&mut conversations, chat_service_user_id)
                    .await;
            }
            self.fill_chat_service_conversation_names(&mut conversations)
                .await;
        }
        let raw_backward_link = body
            .pointer("/_metadata/backwardLink")
            .and_then(Value::as_str)
            .filter(|link| !link.trim().is_empty() && !records.is_empty());
        let mut cursor_rejection_reason = None;
        let next_link = raw_backward_link
            .and_then(
                |link| match normalize_chat_service_catalog_url(link, url.as_str()) {
                    Ok(link) => Some(link),
                    Err(_) => {
                        cursor_rejection_reason = Some(
                            chat_service_catalog_cursor_rejection_reason(link, url.as_str()),
                        );
                        None
                    }
                },
            )
            .map(|link| format!("{CHAT_LIST_CURSOR_PREFIX}{link}"));
        if crate::startup_trace::enabled() {
            crate::startup_trace::event(
                "remote_catalog_source_page",
                crate::startup_trace::generation(),
                &crate::startup_trace::next_operation("chat-service-catalog"),
                &format!(
                    "source=chat_service raw_count={} mapped_count={} hidden_count={} backward_link_present={} cursor_present={} cursor_rejection_reason={} cursor_path_shape={} root_cursor_present={} root_next_link_present={} metadata_present={}",
                    records.len(),
                    conversations.len(),
                    conversations.iter().filter(|chat| chat.provider_hidden == Some(true)).count(),
                    raw_backward_link.is_some(),
                    next_link.is_some(),
                    cursor_rejection_reason.unwrap_or("none"),
                    raw_backward_link
                        .map(|link| chat_service_cursor_path_shape(link, url.as_str()))
                        .unwrap_or_else(|| "none".into()),
                    body.get("backwardLink").is_some() || body.get("nextLink").is_some(),
                    body.get("nextLink").is_some(),
                    body.get("_metadata").is_some()
                ),
            );
        }
        Ok(RemoteChatPage {
            conversations,
            next_link,
            display_user_id,
        })
    }

    /// Builds the richer payload used only after a person avatar is hovered.
    /// The profile remains useful if their calendar is private or unavailable.
    pub async fn chat_profile_hover_details(&self, user_id: &str) -> Result<Value, AppError> {
        let profile = self.chat_user_profile(user_id).await?;
        let address = profile
            .mail
            .as_deref()
            .or(profile.user_principal_name.as_deref())
            .map(str::trim)
            .filter(|address| address.contains('@'));
        let schedule = match address {
            Some(address) => self.profile_calendar_schedule(address).await.ok(),
            None => None,
        };
        let mut value = serde_json::to_value(profile).map_err(|_| {
            AppError::new(
                "teams_profile_unavailable",
                "Não foi possível preparar as informações desse perfil.",
            )
        })?;
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "schedule".to_owned(),
                serde_json::to_value(schedule).unwrap_or(Value::Null),
            );
            object.insert(
                "retrievedAt".to_owned(),
                json!(chrono::Utc::now().timestamp_millis().max(0) as u64),
            );
        }
        Ok(value)
    }

    async fn fill_recent_meeting_previews(
        &self,
        conversations: &mut [Conversation],
        current_user_id: &str,
    ) {
        // Meet Now threads can be returned without a populated lastMessage.
        // Check a small number of rows on the newest catalog page only.
        const MAX_MEETINGS: usize = 8;
        const MESSAGE_LIMIT: usize = 8;
        const CONCURRENT_REQUESTS: usize = 4;
        let candidates = conversations
            .iter()
            .enumerate()
            .filter(|(_, chat)| {
                chat.chat_type == "meeting"
                    && chat.provider_hidden != Some(true)
                    && chat.preview.trim().is_empty()
            })
            .take(MAX_MEETINGS)
            .map(|(index, chat)| (index, chat.id.clone()))
            .collect::<Vec<_>>();
        let requested = candidates.len();
        let mut filled = 0;
        let mut results = stream::iter(candidates)
            .map(|(index, id)| async move {
                let page = tokio::time::timeout(
                    Duration::from_secs(3),
                    self.chat_service_messages_page(&id, current_user_id, None, MESSAGE_LIMIT),
                )
                .await
                .ok()?
                .ok()?;
                let latest = page.messages.iter().max_by(|left, right| {
                    left.created_at
                        .cmp(&right.created_at)
                        .then_with(|| left.id.cmp(&right.id))
                })?;
                Some((index, latest.created_at.clone(), latest.sidebar_preview()))
            })
            .buffer_unordered(CONCURRENT_REQUESTS);
        while let Some(result) = results.next().await {
            let Some((index, timestamp, preview)) = result else {
                continue;
            };
            let chat = &mut conversations[index];
            if chat.last_message_at.as_ref().is_none_or(|previous| &timestamp >= previous) {
                chat.last_message_at = Some(timestamp.clone());
                chat.preview = preview;
                filled += 1;
            }
            if chat.effective_activity_at.as_ref().is_none_or(|previous| &timestamp > previous) {
                chat.effective_activity_at = Some(timestamp);
            }
        }
        if requested != 0 && crate::startup_trace::enabled() {
            crate::startup_trace::event(
                "recent_meeting_previews",
                crate::startup_trace::generation(),
                &crate::startup_trace::next_operation("meeting-previews"),
                &format!("requested={requested} filled={filled}"),
            );
        }
    }

    pub(super) async fn chat_service_messages_page(
        &self,
        chat_id: &str,
        current_user_id: &str,
        cursor: Option<&str>,
        page_size: usize,
    ) -> Result<RemoteMessagePage, AppError> {
        let route = chat_service_messages_route(chat_id)?;
        let url = match cursor {
            Some(cursor) => normalize_chat_service_url(cursor, &route)?,
            None => {
                let mut url = Url::parse(CHAT_SERVICE_ROOT).map_err(|_| {
                    AppError::new("teams_chat_url", "O endereço do Teams é inválido.")
                })?;
                url.path_segments_mut()
                    .map_err(|_| {
                        AppError::new("teams_chat_url", "O endereço do Teams é inválido.")
                    })?
                    .push(chat_id)
                    .push("messages");
                url.query_pairs_mut()
                    .append_pair("pageSize", &page_size.to_string());
                url.to_string()
            }
        };
        let body = self
            .get_chat_service_json(url.as_str(), "carregar mensagens")
            .await?;
        let records = body["messages"].as_array().ok_or_else(|| {
            AppError::new(
                "teams_message_response",
                "O serviço de mensagens do Teams retornou uma lista inválida.",
            )
        })?;
        let messages = records
            .iter()
            .filter_map(|record| map_chat_service_message(chat_id, current_user_id, record))
            .collect();
        let next_link = body
            .pointer("/_metadata/backwardLink")
            .and_then(Value::as_str)
            .filter(|link| !link.trim().is_empty() && *link != url.as_str() && !records.is_empty())
            .and_then(|link| normalize_chat_service_url(link, &route).ok())
            .map(|link| format!("{CHAT_MESSAGE_CURSOR_PREFIX}{link}"));
        Ok(RemoteMessagePage {
            messages,
            next_link,
        })
    }

    pub(super) async fn get_chat_service_json(
        &self,
        url: &str,
        action: &str,
    ) -> Result<Value, AppError> {
        let mut force_refresh_next = false;
        let mut has_refreshed_after_unauthorized = false;
        let mut throttle_retries = 0usize;
        let response = loop {
            let token = if force_refresh_next {
                // Trouter/ChatSvc can reject a still-unexpired token after
                // revocation. Match `session::Session::batch`: force one
                // refresh-token grant and retry the original request.
                force_refresh_next = false;
                self.auth
                    .refresh_access_token(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)
                    .await
            } else {
                self.auth
                    .access_token(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)
                    .await
            }
            .map_err(auth_app_error)?;
            let response = self
                .http
                .get(url)
                .bearer_auth(token)
                .header("Origin", CHAT_SERVICE_ORIGIN)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|_| {
                    AppError::new("connection_lost", "Não foi possível conectar ao Teams.")
                })?;

            if response.status().as_u16() == 401 && !has_refreshed_after_unauthorized {
                has_refreshed_after_unauthorized = true;
                force_refresh_next = true;
                continue;
            }
            if response.status().as_u16() == 429
                && throttle_retries < CHAT_SERVICE_MAX_THROTTLE_RETRIES
            {
                let retry_after = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok());
                throttle_retries += 1;
                tokio::time::sleep(chat_service_retry_delay(retry_after)).await;
                continue;
            }
            break response;
        };
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let code = body
                .pointer("/error/code")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let message = body
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("sem detalhes do serviço Teams");
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else {
                    "teams_chat_request"
                },
                format!(
                    "Não foi possível {action}: HTTP {} ({code}): {message}",
                    status.as_u16()
                ),
            ));
        }
        Ok(body)
    }
}

fn profile_text(profile: &Value, field: &str) -> Option<String> {
    profile
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn normalize_chat_profile_id(id: &str) -> Option<String> {
    let id = id.trim();
    if let Some(bot_id) = id
        .strip_prefix("28:")
        .or_else(|| id.get(..3).filter(|prefix| prefix.eq_ignore_ascii_case("28:")).map(|_| &id[3..]))
    {
        if !bot_id.is_empty()
            && bot_id.len() <= 256
            && bot_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Some(format!("28:{}", bot_id.to_ascii_lowercase()));
        }
        return None;
    }
    let id = id
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        .map(|_| &id[8..])
        .unwrap_or(id)
        .to_ascii_lowercase();
    uuid::Uuid::parse_str(&id).ok().map(|_| id)
}

fn parse_chat_service_profiles(
    body: &Value,
) -> HashMap<String, crate::domain::user::ChatUserProfile> {
    body.get("value")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|profile| {
            let mri = profile.get("mri").and_then(Value::as_str);
            let is_bot = profile
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.eq_ignore_ascii_case("BOT"));
            let raw_id = if is_bot {
                mri?
            } else {
                profile
                    .get("objectId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.trim().is_empty())
                    .or_else(|| mri?.strip_prefix("8:orgid:"))?
            };
            let id = normalize_chat_profile_id(raw_id)?;
            Some((
                id.clone(),
                crate::domain::user::ChatUserProfile {
                    id,
                    display_name: profile_text(profile, "displayName"),
                    mail: profile_text(profile, "email"),
                    user_principal_name: profile_text(profile, "userPrincipalName"),
                    job_title: profile_text(profile, "jobTitle"),
                    department: profile_text(profile, "department"),
                    image_url: profile_text(profile, "imageUri")
                        .filter(|url| url.starts_with("https://") && url.len() <= 4096),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_teams_short_profiles_with_object_id_or_mri() {
        let profiles = parse_chat_service_profiles(&json!({
            "value": [
                {
                    "objectId": "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA",
                    "mri": "8:orgid:ignored",
                    "displayName": "  Ana Example  ",
                    "email": " ana@example.com ",
                    "userPrincipalName": "ana@example.com",
                    "jobTitle": "Engenheira",
                    "department": "Plataforma"
                },
                {
                    "mri": "8:orgid:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                    "displayName": "Beto Example",
                    "email": " "
                },
                { "displayName": "Perfil sem identificador" }
            ]
        }));

        let ana = profiles
            .get("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
            .unwrap();
        assert_eq!(ana.display_name.as_deref(), Some("Ana Example"));
        assert_eq!(ana.mail.as_deref(), Some("ana@example.com"));
        assert_eq!(ana.job_title.as_deref(), Some("Engenheira"));
        assert_eq!(ana.department.as_deref(), Some("Plataforma"));
        let beto = profiles
            .get("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb")
            .unwrap();
        assert_eq!(beto.display_name.as_deref(), Some("Beto Example"));
        assert_eq!(beto.mail, None);
        assert_eq!(profiles.len(), 2);
    }

    #[test]
    fn parses_bot_profiles_without_case_sensitive_type_matching() {
        let profiles = parse_chat_service_profiles(&json!({
            "value": [{
                "type": "bot",
                "mri": "28:ABCDEF01-2345-6789-ABCD-EF0123456789",
                "displayName": "Application Example",
                "imageUri": "https://teams.microsoft.com/profile/image.png"
            }]
        }));

        let profile = profiles
            .get("28:abcdef01-2345-6789-abcd-ef0123456789")
            .expect("bot profile is retained");
        assert_eq!(profile.display_name.as_deref(), Some("Application Example"));
        assert_eq!(
            profile.image_url.as_deref(),
            Some("https://teams.microsoft.com/profile/image.png")
        );
    }
}
