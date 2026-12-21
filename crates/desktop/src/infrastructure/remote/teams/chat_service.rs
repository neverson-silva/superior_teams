use super::*;
use crate::startup_trace::TraceHttpRequest as _;
use futures_util::{StreamExt, stream};

fn chat_service_message_detail<'a>(response: &'a Value, message_id: &str) -> Option<&'a Value> {
    if let Some(messages) = response.get("messages").and_then(Value::as_array) {
        return messages.iter().find(|message| {
            message.get("id").and_then(Value::as_str) == Some(message_id)
                || message.get("id").and_then(Value::as_i64) == message_id.parse::<i64>().ok()
        });
    }
    response
        .get("message")
        .filter(|message| message.is_object())
        .or_else(|| response.is_object().then_some(response))
}

fn chat_service_message_window_url_with_root(
    root: &str,
    chat_id: &str,
    message_id: &str,
) -> Result<Url, AppError> {
    let mut url = Url::parse(&chat_service_messages_route_with_root(root, chat_id)?)
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?
        .push("epochTimeStamp")
        .push(message_id);
    url.query_pairs_mut()
        .append_pair("pageSize", "5")
        .append_pair("direction", "BIDIRECTIONAL")
        .append_pair("includeMetadata", "true")
        .append_pair("locationType", "Primary");
    Ok(url)
}

fn chat_service_profile_request(
    http: &reqwest::Client,
    token: &str,
    mris: &[String],
) -> reqwest::RequestBuilder {
    http.post(CHAT_SERVICE_PROFILE_URL)
        .bearer_auth(token)
        .header("Origin", CHAT_SERVICE_ORIGIN)
        .header("Accept", "application/json")
        .header("x-ms-client-type", "TeamsV2Web")
        .header("x-ms-client-version", MEET_NOW_CLIENT_VERSION)
        .json(mris)
}

fn chat_service_message_page_url(
    route: &str,
    cursor: Option<&str>,
    page_size: usize,
) -> Result<String, AppError> {
    match cursor {
        Some(cursor) => {
            let normalized = normalize_chat_service_url(cursor, route)?;
            let mut url = Url::parse(&normalized)
                .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
            let has_view = url
                .query_pairs()
                .any(|(key, _)| key.eq_ignore_ascii_case("view"));
            if !has_view {
                url.query_pairs_mut()
                    .append_pair("view", "msnp24Equivalent");
            }
            Ok(url.to_string())
        }
        None => {
            let mut url = Url::parse(route)
                .map_err(|_| AppError::new("teams_chat_url", "O endereço do Teams é inválido."))?;
            url.query_pairs_mut()
                .append_pair("view", "msnp24Equivalent")
                .append_pair("pageSize", &page_size.to_string())
                .append_pair("startTime", "1");
            Ok(url.to_string())
        }
    }
}

fn chat_service_message_page_next_link(body: &Value, url: &str, route: &str) -> Option<String> {
    body.pointer("/_metadata/backwardLink")
        .and_then(Value::as_str)
        .filter(|link| !link.trim().is_empty() && *link != url)
        .and_then(|link| normalize_chat_service_url(link, route).ok())
        .map(|link| format!("{CHAT_MESSAGE_CURSOR_PREFIX}{link}"))
}

pub(super) fn chat_service_member_is_application(member: &Value) -> bool {
    super::catalog_mapping::chat_service_value_ci(member, "application").is_some()
        || super::catalog_mapping::chat_service_value_ci(member, "bot").is_some()
        || super::catalog_mapping::chat_service_value_ci(member, "type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("BOT"))
}

pub(super) fn normalized_bot_profile_mri(user_id: &str) -> Option<String> {
    let user_id = user_id.trim();
    let user_id = user_id
        .get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("28:"))
        .map(|_| &user_id[3..])
        .or_else(|| {
            user_id
                .get(..8)
                .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
                .map(|_| &user_id[8..])
        })
        .unwrap_or(user_id);
    normalize_chat_profile_id(&format!("28:{user_id}"))
}

fn looks_like_bot_placeholder(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    value == "bot" || value.starts_with("bot-") || value.starts_with("bot ")
}

fn bot_profile_candidate(chat: &Conversation, current_user_id: &str) -> Option<String> {
    if chat.chat_type != "oneOnOne" {
        return None;
    }

    let app_member = chat.avatar_members.iter().find(|member| {
        member.identity_kind() == crate::domain::message::ConversationParticipantKind::Application
            || looks_like_bot_placeholder(member.display_name.as_deref().unwrap_or_default())
            || looks_like_bot_placeholder(&member.user_id)
    });
    let peer = app_member
        .map(|member| member.user_id.clone())
        .or_else(|| super::catalog_mapping::direct_chat_peer(&chat.id, current_user_id))?;
    let peer_member = chat
        .avatar_members
        .iter()
        .find(|member| crate::domain::message::same_user(&member.user_id, &peer));
    let peer_needs_resolution = app_member.is_some()
        || peer.starts_with("28:")
        || looks_like_bot_placeholder(&chat.title)
        || peer_member.is_none_or(|member| {
            member
                .display_name
                .as_deref()
                .is_none_or(|name| name.trim().is_empty() || looks_like_bot_placeholder(name))
        });
    peer_needs_resolution
        .then(|| normalized_bot_profile_mri(&peer))
        .flatten()
}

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
            let requested_bots = mris.iter().any(|mri| mri.starts_with("28:"));
            let send_request = |token: &str| chat_service_profile_request(&self.http, token, &mris);
            let response = match send_request(&token).send_traced().await {
                Ok(response) => {
                    if let Some(refreshed) = self
                        .auth
                        .retry_token_for_http_challenge(
                            response.status(),
                            response.headers(),
                            TEAMS_SPACES_RESOURCE,
                            TEAMS_SPACES_SCOPE,
                        )
                        .await
                        .map_err(super::auth_app_error)?
                    {
                        token = refreshed;
                        match send_request(&token).send_traced().await {
                            Ok(response) => response,
                            Err(_) => {
                                return Err(AppError::new(
                                    "teams_profile_unavailable",
                                    "Não foi possível carregar as informações do perfil pelo Teams.",
                                ));
                            }
                        }
                    } else {
                        response
                    }
                }
                Err(_) => {
                    return Err(AppError::new(
                        "teams_profile_unavailable",
                        "Não foi possível carregar as informações do perfil pelo Teams.",
                    ));
                }
            };
            if !response.status().is_success() {
                self.auth.note_unrecovered_auth_status(response.status());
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
            if requested_bots && crate::startup_trace::enabled() {
                let rows = body.get("value").and_then(Value::as_array);
                let bot_rows = rows
                    .into_iter()
                    .flatten()
                    .filter(|profile| {
                        profile
                            .get("type")
                            .and_then(Value::as_str)
                            .is_some_and(|kind| kind.eq_ignore_ascii_case("BOT"))
                    })
                    .collect::<Vec<_>>();
                let type_summary = rows
                    .into_iter()
                    .flatten()
                    .filter_map(|profile| profile.get("type").and_then(Value::as_str))
                    .map(str::to_ascii_lowercase)
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .take(5)
                    .collect::<Vec<_>>()
                    .join(",");
                let first_bot = bot_rows.first().copied();
                let mri_namespace = first_bot
                    .and_then(|profile| profile.get("mri"))
                    .and_then(Value::as_str)
                    .map(|mri| {
                        if mri.starts_with("28:") {
                            "28"
                        } else if mri.starts_with("8:orgid:") {
                            "8:orgid"
                        } else {
                            "other"
                        }
                    })
                    .unwrap_or("missing");
                crate::startup_trace::event(
                    "chat_service.bot_profile_payload",
                    crate::startup_trace::generation(),
                    "fetch-short-profile",
                    &format!(
                        "requested={} top_keys={} value_is_array={} rows={} bot_rows={} types={} bot_mri_namespace={} bot_image_uri_present={}",
                        mris.len(),
                        body.as_object()
                            .map(|object| object.keys().cloned().collect::<Vec<_>>().join(","))
                            .unwrap_or_else(|| "none".to_owned()),
                        rows.is_some(),
                        rows.map_or(0, Vec::len),
                        bot_rows.len(),
                        if type_summary.is_empty() {
                            "none"
                        } else {
                            &type_summary
                        },
                        mri_namespace,
                        first_bot
                            .and_then(|profile| profile.get("imageUri"))
                            .and_then(Value::as_str)
                            .is_some_and(|uri| !uri.trim().is_empty())
                    ),
                );
            }
            profiles.extend(parse_chat_service_profiles(&body));
        }
        Ok(profiles)
    }

    pub(super) async fn fill_chat_service_conversation_names(
        &self,
        conversations: &mut [Conversation],
        current_user_id: &str,
    ) {
        let bot_candidates = conversations
            .iter()
            .enumerate()
            .filter_map(|(index, chat)| {
                bot_profile_candidate(chat, current_user_id).map(|mri| (index, mri))
            })
            .collect::<Vec<_>>();
        let mut ids = conversations
            .iter()
            .flat_map(|chat| chat.avatar_members.iter())
            // Bot roster names can be generic or stale. ChatSvc's bot profile
            // is the authoritative identity for a one-to-one app conversation,
            // so resolve it even when the roster already supplied a label.
            .filter(|member| {
                member.display_name.is_none()
                    || member.identity_kind()
                        == crate::domain::message::ConversationParticipantKind::Application
            })
            .map(|member| member.user_id.to_ascii_lowercase())
            .filter(|id| normalize_chat_profile_id(id).is_some())
            .collect::<Vec<_>>();
        ids.extend(bot_candidates.iter().map(|(_, mri)| mri.clone()));
        ids.sort_unstable();
        ids.dedup();
        let profiles = if ids.is_empty() {
            HashMap::new()
        } else {
            self.chat_service_profiles(ids).await.unwrap_or_default()
        };

        for (index, mri) in bot_candidates {
            let Some(display_name) = profiles
                .get(&mri)
                .and_then(|profile| profile.display_name.as_deref())
                .filter(|name| !name.trim().is_empty())
            else {
                continue;
            };
            let chat = &mut conversations[index];
            chat.title = display_name.to_owned();
            if let Some(member) = chat.avatar_members.iter_mut().find(|member| {
                normalized_bot_profile_mri(&member.user_id).as_deref() == Some(mri.as_str())
                    || looks_like_bot_placeholder(
                        member.display_name.as_deref().unwrap_or_default(),
                    )
            }) {
                member.user_id = mri.clone();
                member.display_name = Some(display_name.to_owned());
            } else {
                chat.avatar_members
                    .push(crate::domain::message::ConversationParticipant {
                        user_id: mri,
                        display_name: Some(display_name.to_owned()),
                    });
            }
        }

        for chat in conversations {
            for member in &mut chat.avatar_members {
                if let Some(profile_name) = profiles
                    .get(&member.user_id.to_ascii_lowercase())
                    .and_then(|profile| profile.display_name.as_ref())
                {
                    if member.identity_kind()
                        == crate::domain::message::ConversationParticipantKind::Application
                        || member.display_name.is_none()
                    {
                        member.display_name = Some(profile_name.clone());
                    }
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

    pub(super) async fn chat_service_root(&self) -> String {
        super::transport::resolve_chat_service_root(
            &self.auth,
            &self.authz_cache,
            CHAT_SERVICE_ROOT,
        )
        .await
    }

    pub(super) async fn chat_service_messages_route(
        &self,
        chat_id: &str,
    ) -> Result<String, AppError> {
        let root = self.chat_service_root().await;
        chat_service_messages_route_with_root(&root, chat_id)
    }

    pub(super) async fn list_chat_service_page(
        &self,
        current_user_id: &str,
        cursor: Option<&str>,
        enrich: bool,
    ) -> Result<RemoteChatPage, AppError> {
        let root = self.chat_service_root().await;
        let url = match cursor.and_then(|value| value.strip_prefix(CHAT_LIST_CURSOR_PREFIX)) {
            Some(value) => normalize_chat_service_catalog_url(value, &root)?,
            None => {
                let mut url = Url::parse(&root).map_err(|_| {
                    AppError::new("teams_chat_url", "O endereço do Teams é inválido.")
                })?;
                let view =
                    if self.auth.account_kind() == crate::domain::account::AccountKind::Personal {
                        "mychats"
                    } else {
                        "msnp24Equivalent"
                    };
                url.query_pairs_mut()
                    .append_pair("view", view)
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
            self.fill_chat_service_conversation_names(&mut conversations, chat_service_user_id)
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
                    conversations
                        .iter()
                        .filter(|chat| chat.provider_hidden == Some(true))
                        .count(),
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
        let schedule_request = async {
            match address {
                Some(address) => self.profile_calendar_schedule(address).await.ok(),
                None => None,
            }
        };
        let presence_request = crate::infrastructure::remote::teams_presence::profile_card_presence(
            &self.auth,
            &profile.id,
        );
        let org_request = self.chat_user_org_chart(&profile.id);
        let (schedule, presence, org_chart) =
            tokio::join!(schedule_request, presence_request, org_request);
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
            if let Ok(presence) = presence
                && let Some(fields) = presence.as_object()
            {
                object.extend(
                    fields
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone())),
                );
            }
            if let Ok(org_chart) = org_chart {
                object.insert("orgChart".to_owned(), org_chart);
            }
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
            if chat
                .last_message_at
                .as_ref()
                .is_none_or(|previous| &timestamp >= previous)
            {
                chat.last_message_at = Some(timestamp.clone());
                chat.preview = preview;
                filled += 1;
            }
            if chat
                .effective_activity_at
                .as_ref()
                .is_none_or(|previous| &timestamp > previous)
            {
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
        let route = self.chat_service_messages_route(chat_id).await?;
        let url = chat_service_message_page_url(&route, cursor, page_size)?;
        let body = self
            .get_chat_service_json(url.as_str(), "carregar mensagens")
            .await?;
        let records = body["messages"].as_array().ok_or_else(|| {
            AppError::new(
                "teams_message_response",
                "O serviço de mensagens do Teams retornou uma lista inválida.",
            )
        })?;
        let event_participant_ids = records
            .iter()
            .flat_map(chat_service_event_participant_ids)
            .collect::<Vec<_>>();
        let event_names = if event_participant_ids.is_empty() {
            HashMap::new()
        } else {
            self.chat_service_profile_names(event_participant_ids).await
        };
        let messages = records
            .iter()
            .filter_map(|record| {
                map_chat_service_message_with_event_names(
                    chat_id,
                    current_user_id,
                    record,
                    &event_names,
                )
            })
            .collect();
        let next_link = chat_service_message_page_next_link(&body, &url, &route);
        Ok(RemoteMessagePage {
            messages,
            next_link,
        })
    }

    /// Reads one message from ChatSvc, whose message-detail route is available
    /// with the Teams token even when Graph `Chat.Read` is not consented.
    pub(super) async fn chat_service_message_details(
        &self,
        chat_id: &str,
        message_id: &str,
        current_user_id: &str,
    ) -> Result<Option<Message>, AppError> {
        let message_id = message_id.trim();
        if message_id.is_empty()
            || message_id.len() > 32
            || !message_id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(AppError::new(
                "teams_message_id",
                "O identificador da mensagem do Teams é inválido.",
            ));
        }
        let root = self.chat_service_root().await;
        let url = chat_service_message_window_url_with_root(&root, chat_id, message_id)?;
        let response = self
            .get_chat_service_json(url.as_str(), "carregar detalhes da mensagem")
            .await?;
        let Some(message) = chat_service_message_detail(&response, message_id) else {
            return Ok(None);
        };
        let event_participant_ids = chat_service_event_participant_ids(message);
        let event_names = if event_participant_ids.is_empty() {
            HashMap::new()
        } else {
            self.chat_service_profile_names(event_participant_ids).await
        };
        Ok(map_chat_service_message_with_event_names(
            chat_id,
            current_user_id,
            message,
            &event_names,
        ))
    }

    pub(super) async fn get_chat_service_json(
        &self,
        url: &str,
        action: &str,
    ) -> Result<Value, AppError> {
        let mut next_refresh_claims: Option<Option<String>> = None;
        let mut has_refreshed_after_unauthorized = false;
        let mut throttle_retries = 0usize;
        let origin = super::transport::transport_origin(self.auth.account_kind());
        let response = loop {
            let (force_refresh, claims) = match next_refresh_claims.take() {
                Some(claims) => (true, claims),
                None => (false, None),
            };
            let credential = super::transport::acquire_transport_credential(
                &self.auth,
                &self.authz_cache,
                CHAT_SERVICE_RESOURCE,
                CHAT_SERVICE_SCOPE,
                force_refresh,
                claims.as_deref(),
            )
            .await
            .map_err(auth_app_error)?;
            let response = credential
                .apply_to_chat_request(self.http.get(url))
                .header("Origin", origin)
                .header("Accept", "application/json")
                .send_traced()
                .await
                .map_err(|_| {
                    AppError::new("connection_lost", "Não foi possível conectar ao Teams.")
                })?;

            let claims = crate::auth::parse_www_authenticate_claims(response.headers());
            if !has_refreshed_after_unauthorized
                && (response.status().as_u16() == 401
                    || (response.status().as_u16() == 403 && claims.is_some()))
            {
                has_refreshed_after_unauthorized = true;
                next_refresh_claims = Some(claims);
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
            self.auth.note_unrecovered_auth_status(status);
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
    if let Some(bot_id) = id.strip_prefix("28:").or_else(|| {
        id.get(..3)
            .filter(|prefix| prefix.eq_ignore_ascii_case("28:"))
            .map(|_| &id[3..])
    }) {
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
    fn message_history_requests_use_the_teams_view_and_start_time() {
        let route = chat_service_messages_route("19:bot@unq.gbl.spaces").unwrap();
        let request =
            Url::parse(&chat_service_message_page_url(&route, None, 50).unwrap()).unwrap();
        let query = request.query_pairs().collect::<HashMap<_, _>>();

        assert_eq!(
            query.get("view").map(|value| value.as_ref()),
            Some("msnp24Equivalent")
        );
        assert_eq!(
            query.get("pageSize").map(|value| value.as_ref()),
            Some("50")
        );
        assert_eq!(
            query.get("startTime").map(|value| value.as_ref()),
            Some("1")
        );

        let cursor = format!("{route}?pageSize=50&syncState=older");
        let request =
            Url::parse(&chat_service_message_page_url(&route, Some(&cursor), 50).unwrap()).unwrap();
        let query = request.query_pairs().collect::<HashMap<_, _>>();
        assert_eq!(
            query.get("view").map(|value| value.as_ref()),
            Some("msnp24Equivalent")
        );
        assert_eq!(
            query.get("syncState").map(|value| value.as_ref()),
            Some("older")
        );
    }

    #[test]
    fn empty_message_pages_keep_their_older_cursor() {
        let route = chat_service_messages_route("19:bot@unq.gbl.spaces").unwrap();
        let page_url = chat_service_message_page_url(&route, None, 50).unwrap();
        let backward = format!("{route}?pageSize=50&syncState=older");
        let body = json!({
            "messages": [],
            "_metadata": {"backwardLink": backward}
        });

        let cursor = chat_service_message_page_next_link(&body, &page_url, &route)
            .expect("empty page may still point to older history");
        assert!(cursor.starts_with(CHAT_MESSAGE_CURSOR_PREFIX));
    }

    #[test]
    fn chat_service_catalog_preview_uses_the_shared_markup_formatter() {
        let conversation = map_chat_service_conversation(
            &json!({
                "id": "19:group-chat@thread.v2",
                "members": [],
                "lastMessage": {
                    "id": "message-1",
                    "messagetype": "RichText",
                    "originalarrivaltime": "2026-12-16T12:00:00Z",
                    "from": {"mri":"8:orgid:other-user", "displayName":"Oziel Pereira Neves"},
                    "content": "<p>Oziel Pereira Neves:</p><p>Vitor, eu consegui finalizar.</p>"
                }
            }),
            "current-user",
            0,
        )
        .expect("synthetic ChatSvc conversation should map");

        assert_eq!(
            conversation.preview,
            "Oziel Pereira Neves: Vitor, eu consegui finalizar."
        );
        assert!(!conversation.preview.contains('\n'));
    }

    #[test]
    fn bot_profile_request_matches_teams_client_headers() {
        let request = chat_service_profile_request(
            &reqwest::Client::new(),
            "test-token",
            &["28:example-bot".to_owned()],
        )
        .build()
        .expect("profile request is well formed");
        assert_eq!(request.headers()["x-ms-client-type"], "TeamsV2Web");
        assert_eq!(
            request.headers()["x-ms-client-version"],
            MEET_NOW_CLIENT_VERSION
        );
        assert_eq!(request.headers()["origin"], CHAT_SERVICE_ORIGIN);
        assert_eq!(
            request.body().and_then(reqwest::Body::as_bytes),
            Some(&b"[\"28:example-bot\"]"[..])
        );
    }

    #[test]
    fn chat_service_message_detail_selects_the_requested_message() {
        let response = json!({
            "messages": [
                {"id": "100", "content": "other"},
                {
                    "id": 200,
                    "originalarrivaltime": "2026-12-11T12:00:00Z",
                    "messagetype": "RichText",
                    "from": {"mri": "28:app-guid", "displayName": "Comunicados"},
                    "content": "<div><attachment id=\"card-1\"></attachment></div>",
                    "attachments": [{
                        "id": "card-1",
                        "contentType": "application/vnd.microsoft.card.adaptive",
                        "content": {
                            "type": "AdaptiveCard",
                            "version": "1.4",
                            "body": [
                                {"type": "TextBlock", "text": "Título do aviso", "weight": "Bolder"},
                                {"type": "TextBlock", "text": "Parágrafo completo do comunicado."}
                            ],
                            "actions": [{
                                "type": "Action.OpenUrl",
                                "title": "Abrir comunicado",
                                "url": "https://example.com/aviso"
                            }]
                        }
                    }]
                }
            ]
        });

        let detail = chat_service_message_detail(&response, "200").unwrap();
        let message = map_chat_service_message("chat-id", "current-user", detail)
            .expect("detail maps to a domain message");
        assert_eq!(message.sender_name, "Comunicados");
        assert_eq!(message.content.attachments.len(), 1);
        assert!(message.content.blocks.iter().any(|block| matches!(
            block,
            crate::domain::message_content::MessageBlock::Card { title, blocks, actions, .. }
                if title == "Título do aviso"
                    && blocks.iter().any(|block| matches!(
                        block,
                        crate::domain::message_content::MessageBlock::Text { text }
                            if text == "Parágrafo completo do comunicado."
                    ))
                    && actions.iter().any(|action| action.label == "Abrir comunicado")
        )));
        assert!(chat_service_message_detail(&response, "300").is_none());
    }

    #[test]
    fn native_chat_service_card_properties_are_normalized_and_rendered() {
        let card_content = json!({
            "type": "AdaptiveCard",
            "version": "1.0",
            "futureHostProperty": {"retained": true},
            "body": [
                {
                    "type": "TextBlock",
                    "text": "[ERRATA] Conversa Franca",
                    "weight": "Bolder",
                    "size": "extraLarge",
                    "wrap": true
                },
                {"type": "TextBlock", "text": "Parágrafo completo do comunicado.", "wrap": true}
            ],
            "actions": [{
                "type": "Action.OpenUrl",
                "title": "Mande aqui sua pergunta",
                "url": "https://example.com/form"
            }]
        });
        let card_record = json!({
            "cardClientId": "card-1",
            "appId": "app-1",
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": card_content,
            "futureProviderField": "retained"
        });
        let card_records = json!([card_record.clone()]);
        let mut normalized_attachment = card_record.clone();
        normalized_attachment["id"] = json!("card-1");
        normalized_attachment["teamsAppId"] = json!("app-1");

        for (cards, include_normalized_attachment) in [
            (card_records.clone(), false),
            (json!(serde_json::to_string(&card_records).unwrap()), true),
        ] {
            let mut native = json!({
                "id": "200",
                "originalarrivaltime": "2026-12-11T12:00:00Z",
                "messagetype": "RichText/Media_Card",
                "from": {"mri": "28:app-guid", "displayName": "Comunicados"},
                "content": "",
                "properties": {"cards": cards}
            });
            if include_normalized_attachment {
                native["attachments"] = json!([normalized_attachment.clone()]);
            }

            let message = map_chat_service_message("chat-id", "current-user", &native)
                .expect("native card message should map");
            assert_eq!(message.content.attachments.len(), 1);
            assert_eq!(
                message.content.attachments[0]["content"]["futureHostProperty"]["retained"],
                true
            );
            assert_eq!(
                message.content.attachments[0]["futureProviderField"],
                "retained"
            );
            assert_eq!(message.content.attachments[0]["teamsAppId"], "app-1");
            assert!(message.content.blocks.iter().any(|block| matches!(
                block,
                crate::domain::message_content::MessageBlock::Card { title, blocks, actions, .. }
                    if title == "[ERRATA] Conversa Franca"
                        && blocks.iter().any(|block| matches!(
                            block,
                            crate::domain::message_content::MessageBlock::Text { text }
                                if text == "Parágrafo completo do comunicado."
                        ))
                        && actions.iter().any(|action| action.label == "Mande aqui sua pergunta")
            )));
        }
    }

    #[test]
    fn native_media_card_swift_payload_is_decoded_and_deduplicated() {
        use base64::Engine as _;

        let card_content = json!({
            "type": "AdaptiveCard",
            "version": "1.0",
            "body": [
                {"type": "TextBlock", "text": "Comunicado com card", "weight": "Bolder"},
                {"type": "TextBlock", "text": "Conteúdo integral do aviso."}
            ],
            "actions": [{
                "type": "Action.OpenUrl",
                "title": "Abrir formulário",
                "url": "https://example.com/form"
            }]
        });
        let card_attachment = json!({
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": card_content
        });
        let swift_payload = json!({"type": "message/card", "attachments": [card_attachment]});
        let encoded = base64::engine::general_purpose::STANDARD
            .encode(serde_json::to_vec(&swift_payload).unwrap());

        for include_property_card in [false, true] {
            let mut native = json!({
                "id": "300",
                "originalarrivaltime": "2026-12-11T12:00:00Z",
                "messagetype": "RichText/Media_Card",
                "from": {"mri": "28:app-guid", "displayName": "Comunicados"},
                "content": format!("<URIObject type=\"SWIFT.1\"><Swift b64=\"{encoded}\"/></URIObject>"),
                "properties": {}
            });
            if include_property_card {
                native["properties"]["cards"] = json!([{
                    "cardClientId": "card-1",
                    "contentType": "application/vnd.microsoft.card.adaptive",
                    "content": card_content
                }]);
            }

            let message = map_chat_service_message("chat-id", "current-user", &native)
                .expect("native media-card message should map");
            assert_eq!(message.content.attachments.len(), 1);
            assert!(message.content.blocks.iter().any(|block| matches!(
                block,
                crate::domain::message_content::MessageBlock::Card { title, blocks, actions, .. }
                    if title == "Comunicado com card"
                        && blocks.iter().any(|block| matches!(
                            block,
                            crate::domain::message_content::MessageBlock::Text { text }
                                if text == "Conteúdo integral do aviso."
                        ))
                        && actions.iter().any(|action| action.label == "Abrir formulário")
            )));
            if include_property_card {
                assert_eq!(message.content.attachments[0]["id"], "card-1");
            } else {
                assert_eq!(message.content.attachments[0]["id"], "swift-0");
            }
        }
    }

    #[test]
    fn chat_service_message_window_matches_tauri_repair_route() {
        let url = chat_service_message_window_url("19:user_bot@unq.gbl.spaces", "1791368000030")
            .expect("valid ChatSvc window URL");
        assert!(
            url.path()
                .ends_with("/messages/epochTimeStamp/1791368000030")
        );
        let query = url.query_pairs().collect::<HashMap<_, _>>();
        assert_eq!(query.get("pageSize").map(|value| value.as_ref()), Some("5"));
        assert_eq!(
            query.get("direction").map(|value| value.as_ref()),
            Some("BIDIRECTIONAL")
        );
        assert_eq!(
            query.get("includeMetadata").map(|value| value.as_ref()),
            Some("true")
        );
        assert_eq!(
            query.get("locationType").map(|value| value.as_ref()),
            Some("Primary")
        );
    }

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
