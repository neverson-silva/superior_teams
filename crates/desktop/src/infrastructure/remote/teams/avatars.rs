use super::{message_media::read_bounded_media_body, *};
use crate::startup_trace::TraceHttpRequest as _;
use futures_util::StreamExt;

const CUSTOM_AVATAR_MAX_BYTES: usize = 8 * 1024 * 1024;

fn trace_custom_avatar(key: &str, fields: &str) {
    if crate::startup_trace::enabled() {
        crate::startup_trace::event(
            "avatar.chat_custom",
            crate::startup_trace::generation(),
            "custom-photo",
            &format!(
                "chat_key_hash={} {fields}",
                crate::startup_trace::short_hash(key)
            ),
        );
    }
}

impl StartupData {
    /// Loads the same 96x96 Graph profile photos requested by the Tauri chat
    /// list, with bounded concurrency. Missing/unsupported photos are cached
    /// as `None` by the caller so an absent photo does not trigger every launch.
    pub async fn chat_custom_avatar_photos(
        &self,
        items: &[Conversation],
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        self.chat_custom_avatar_photos_with_account(items, None)
            .await
    }

    pub async fn chat_custom_avatar_photos_to_disk(
        &self,
        account_id: &str,
        items: &[Conversation],
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        self.chat_custom_avatar_photos_with_account(items, Some(account_id))
            .await
    }

    async fn chat_custom_avatar_photos_with_account(
        &self,
        items: &[Conversation],
        cache_account_id: Option<&str>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        let candidates = items
            .iter()
            .filter(|item| item.has_custom_avatar)
            .filter_map(|item| {
                item.avatar_photo_ref
                    .as_deref()
                    .map(|reference| (item.id.clone(), reference.to_owned()))
            })
            .take(32)
            .collect::<Vec<_>>();
        let candidate_count = candidates.len();
        trace_custom_avatar(
            "batch",
            &format!("stage=discovered candidates={candidate_count}"),
        );
        let cache_account = cache_account_id.map(str::to_owned);
        let fetched = futures_util::stream::iter(candidates)
            .map(|(chat_id, reference)| {
                let startup_data = self.clone();
                let cache_account = cache_account.clone();
                async move {
                    let key = format!("chat-avatar:{}", chat_id.to_ascii_lowercase());
                    (
                        chat_id,
                        startup_data
                            .fetch_custom_avatar_photo(&reference, cache_account.as_deref(), &key)
                            .await,
                    )
                }
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        let resolved = fetched
            .into_iter()
            .filter_map(|(chat_id, photo)| photo.map(|photo| (chat_id, Some(photo))))
            .collect::<HashMap<_, _>>();
        trace_custom_avatar(
            "batch",
            &format!(
                "stage=completed resolved={} candidates={}",
                resolved.len(),
                candidate_count
            ),
        );
        Ok(resolved)
    }

    async fn fetch_custom_avatar_photo(
        &self,
        reference: &str,
        cache_account_id: Option<&str>,
        key: &str,
    ) -> Option<String> {
        let _permit = match CHAT_AVATAR_DOWNLOADS.acquire().await {
            Ok(permit) => permit,
            Err(_) => {
                trace_custom_avatar(key, "stage=failed reason=download_limit_closed");
                return None;
            }
        };
        let url = match validated_chat_avatar_url(reference) {
            Ok(url) => url,
            Err(error) => {
                trace_custom_avatar(
                    key,
                    &format!("stage=failed reason=invalid_reference code={}", error.code),
                );
                return None;
            }
        };
        let mut token = match self.teams_media_token(false).await {
            Ok(token) => token,
            Err(error) => {
                trace_custom_avatar(
                    key,
                    &format!("stage=failed reason=media_auth code={}", error.code),
                );
                return None;
            }
        };
        let mut response = match self.request_teams_media_image(&url, &token).await {
            Ok(response) => response,
            Err(error) => {
                trace_custom_avatar(
                    key,
                    &format!("stage=failed reason=media_request code={}", error.code),
                );
                return None;
            }
        };
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            token = match self.teams_media_token(true).await {
                Ok(token) => token,
                Err(error) => {
                    trace_custom_avatar(
                        key,
                        &format!("stage=failed reason=media_auth_refresh code={}", error.code),
                    );
                    return None;
                }
            };
            response = match self.request_teams_media_image(&url, &token).await {
                Ok(response) => response,
                Err(error) => {
                    trace_custom_avatar(
                        key,
                        &format!("stage=failed reason=media_retry code={}", error.code),
                    );
                    return None;
                }
            };
        }
        if !response.status().is_success() {
            trace_custom_avatar(
                key,
                &format!(
                    "stage=failed reason=http_status status={}",
                    response.status().as_u16()
                ),
            );
            return None;
        }
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let declared_mime_supported = matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        );
        let bytes = match read_bounded_media_body(response, CUSTOM_AVATAR_MAX_BYTES).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                trace_custom_avatar(key, "stage=failed reason=empty_body");
                return None;
            }
            Err(error) => {
                let reason = if error.is_timeout() {
                    "read_timeout"
                } else if error.is_body() {
                    "read_body"
                } else {
                    "read_response"
                };
                trace_custom_avatar(key, &format!("stage=failed reason={reason}"));
                return None;
            }
        };
        let Some(actual_mime) = avatar_image_mime(&bytes) else {
            trace_custom_avatar(
                key,
                &format!(
                    "stage=failed reason=unsupported_image declared_mime_supported={declared_mime_supported}"
                ),
            );
            return None;
        };
        let stored = persist_fetched_avatar(cache_account_id, key, actual_mime, &bytes);
        if stored.is_some() {
            trace_custom_avatar(
                key,
                &format!(
                    "stage=resolved status=200 mime={actual_mime} bytes={}",
                    bytes.len()
                ),
            );
        } else {
            trace_custom_avatar(key, "stage=failed reason=cache_write");
        }
        stored
    }

    pub async fn chat_avatar_photos(
        &self,
        user_ids: Vec<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        self.chat_avatar_photos_inner(user_ids, None, None).await
    }

    pub async fn chat_avatar_photos_to_disk(
        &self,
        cache_account_id: &str,
        user_ids: Vec<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        self.chat_avatar_photos_inner(user_ids, None, Some(cache_account_id))
            .await
    }

    pub async fn chat_avatar_photos_for_account(
        &self,
        user_ids: Vec<String>,
        current_user_id: Option<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        let cache_account = current_user_id.clone();
        self.chat_avatar_photos_inner(user_ids, current_user_id, cache_account.as_deref())
            .await
    }

    async fn chat_avatar_photos_inner(
        &self,
        user_ids: Vec<String>,
        current_user_id: Option<String>,
        cache_account_id: Option<&str>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        let _permit = CHAT_PROFILE_PHOTO_REQUESTS.acquire().await.map_err(|_| {
            AppError::new(
                "chat_avatar_unavailable",
                "Não foi possível iniciar a consulta das fotos dos participantes.",
            )
        })?;
        let batch_started = std::time::Instant::now();
        let normalized_ids = user_ids
            .into_iter()
            .map(|id| profile_user_id(&id))
            .collect::<Vec<_>>();
        let mut ids = normalized_ids
            .iter()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .cloned()
            .collect::<Vec<_>>();
        let mut bot_ids = normalized_ids
            .into_iter()
            .filter(|id| valid_bot_profile_id(id))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        bot_ids.sort_unstable();
        bot_ids.dedup();
        ids.extend(bot_ids.iter().cloned());
        ids.truncate(64);
        let allowed_ids = ids
            .iter()
            .cloned()
            .collect::<std::collections::HashSet<_>>();
        bot_ids.retain(|id| allowed_ids.contains(id));
        ids.retain(|id| uuid::Uuid::parse_str(id).is_ok());
        let ids_len = allowed_ids.len();

        let current_user_id = current_user_id
            .map(|id| profile_user_id(&id))
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .filter(|id| ids.contains(id));
        if let Some(current_user_id) = current_user_id.as_ref() {
            ids.retain(|id| id != current_user_id);
        }

        if ids.is_empty() && current_user_id.is_none() && bot_ids.is_empty() {
            return Ok(HashMap::new());
        }

        // The signed-in user's photo is resolved independently through
        // `/me/photo` with `User.Read`, matching the Tauri ProfilePhoto path.
        // Do not make that request depend on the broader permission needed
        // for directory participants.
        let (token, mut request_error) = if ids.is_empty() {
            (None, None)
        } else {
            match self
                .auth
                .access_token("https://graph.microsoft.com", PROFILE_PHOTO_SCOPE)
                .await
            {
                Ok(token) => (Some(token), None),
                Err(error) if current_user_id.is_some() => (None, Some(auth_app_error(error))),
                Err(error) => return Err(auth_app_error(error)),
            }
        };

        let cache_account = cache_account_id.map(str::to_owned);
        let mut tasks = tokio::task::JoinSet::new();
        // Bot/application profiles use ChatSvc while human avatars use Graph.
        // Resolve them concurrently: previously the bot lookup started only
        // after every Graph photo request had drained the JoinSet, so a slow
        // batch could hit the startup timeout before the app icon was fetched.
        let bot_fetch_task = (!bot_ids.is_empty()).then(|| {
            let startup_data = self.clone();
            let requested_bot_ids = bot_ids.clone();
            let cache_account = cache_account.clone();
            tokio::spawn(async move {
                let started = std::time::Instant::now();
                let profiles = startup_data
                    .chat_service_profiles(requested_bot_ids.clone())
                    .await?;
                let profile_count = profiles.len();
                let image_url_count = requested_bot_ids
                    .iter()
                    .filter(|id| {
                        profiles
                            .get(*id)
                            .and_then(|profile| profile.image_url.as_deref())
                            .is_some()
                    })
                    .count();
                let trusted_url_count = requested_bot_ids
                    .iter()
                    .filter(|id| {
                        profiles
                            .get(*id)
                            .and_then(|profile| profile.image_url.as_deref())
                            .is_some_and(|url| validated_bot_profile_image_url(url).is_some())
                    })
                    .count();
                let fetched = futures_util::stream::iter(requested_bot_ids.iter().cloned())
                    .map(|id| {
                        let image_url = profiles
                            .get(&id)
                            .and_then(|profile| profile.image_url.clone());
                        let startup_data = startup_data.clone();
                        let cache_account = cache_account.clone();
                        async move {
                            let (photo, failure) = match image_url {
                                Some(url) => {
                                    startup_data
                                        .fetch_bot_profile_photo(
                                            &url,
                                            cache_account.as_deref(),
                                            &id,
                                        )
                                        .await
                                }
                                None => (None, Some("profile_image_missing".to_owned())),
                            };
                            (id, photo, failure)
                        }
                    })
                    .buffer_unordered(4)
                    .collect::<Vec<_>>()
                    .await;
                let photo_count = fetched
                    .iter()
                    .filter(|(_, photo, _)| photo.is_some())
                    .count();
                let mut failure_counts = std::collections::BTreeMap::<String, usize>::new();
                for (_, _, failure) in &fetched {
                    if let Some(failure) = failure {
                        *failure_counts.entry(failure.clone()).or_default() += 1;
                    }
                }
                let failure_summary = failure_counts
                    .iter()
                    .map(|(reason, count)| format!("{reason}:{count}"))
                    .collect::<Vec<_>>()
                    .join(",");
                if crate::startup_trace::enabled() {
                    crate::startup_trace::event(
                        "avatar.bot_profile_batch",
                        crate::startup_trace::generation(),
                        "bot-avatar-batch",
                        &format!(
                            "requested={} profiles={} image_urls={} trusted_urls={} photos={} fetch_outcomes={} elapsed_us={}",
                            requested_bot_ids.len(),
                            profile_count,
                            image_url_count,
                            trusted_url_count,
                            photo_count,
                            if failure_summary.is_empty() { "none" } else { &failure_summary },
                            started.elapsed().as_micros()
                        ),
                    );
                }
                Ok::<_, AppError>(
                    fetched
                        .into_iter()
                        .map(|(id, photo, _)| (id, photo))
                        .collect::<Vec<_>>(),
                )
            })
        });
        if let Some(id) = current_user_id {
            let startup_data = self.clone();
            let http = self.http.clone();
            let fallback_token = token.clone();
            let cache_account = cache_account.clone();
            tasks.spawn(async move {
                let primary_result = startup_data
                    .current_user_photo_for_cache(cache_account.as_deref(), &id)
                    .await;
                let result = if matches!(&primary_result, Ok(Some(_))) {
                    primary_result
                } else if let Some(fallback_token) = fallback_token {
                    match graph_profile_photo_for_cache(
                        &http,
                        &fallback_token,
                        &id,
                        cache_account.as_deref(),
                    )
                    .await
                    {
                        Ok(Some(photo)) => Ok(Some(photo)),
                        Ok(None) | Err(_) => primary_result,
                    }
                } else {
                    primary_result
                };
                (id, result)
            });
        }

        let mut photos = HashMap::new();
        let mut pending = ids.into_iter();
        // Avatares visíveis são o gargalo percebido; 8 requisições simultâneas
        // mantêm o primeiro quadro preenchido em poucos ciclos sem saturar a
        // rede (o lote continua limitado a 64 ids por chamada).
        if let Some(token) = token.as_deref() {
            for _ in 0..8 {
                if let Some(id) = pending.next() {
                    let http = self.http.clone();
                    let token = token.to_owned();
                    let cache_account = cache_account.clone();
                    tasks.spawn(async move {
                        let photo = graph_profile_photo_for_cache(
                            &http,
                            &token,
                            &id,
                            cache_account.as_deref(),
                        )
                        .await;
                        (id, photo)
                    });
                }
            }
        }

        while let Some(result) = tasks.join_next().await {
            match result {
                Ok((id, Ok(photo))) => {
                    photos.insert(id, photo);
                }
                Ok((_, Err(error))) => {
                    request_error.get_or_insert(error);
                }
                Err(_) => {
                    request_error.get_or_insert_with(|| {
                        AppError::new(
                            "graph_connection",
                            "Não foi possível concluir a consulta das fotos dos participantes.",
                        )
                    });
                }
            }
            if let (Some(id), Some(token)) = (pending.next(), token.as_deref()) {
                let http = self.http.clone();
                let token = token.to_owned();
                let cache_account = cache_account.clone();
                tasks.spawn(async move {
                    let photo =
                        graph_profile_photo_for_cache(&http, &token, &id, cache_account.as_deref())
                            .await;
                    (id, photo)
                });
            }
        }
        if let Some(bot_fetch_task) = bot_fetch_task {
            match bot_fetch_task.await {
                Ok(Ok(fetched)) => photos.extend(fetched),
                Ok(Err(error)) => {
                    if crate::startup_trace::enabled() {
                        crate::startup_trace::event(
                            "avatar.bot_profile_batch_failed",
                            crate::startup_trace::generation(),
                            "bot-avatar-batch",
                            &format!("code={}", error.code),
                        );
                    }
                    request_error.get_or_insert(error);
                }
                Err(_) => {
                    request_error.get_or_insert_with(|| {
                        AppError::new(
                            "teams_profile_unavailable",
                            "Não foi possível carregar as informações do perfil pelo Teams.",
                        )
                    });
                }
            }
        }
        if crate::startup_trace::enabled() {
            crate::startup_trace::event(
                "avatar.batch_done",
                crate::startup_trace::generation(),
                "avatar-batch",
                &format!(
                    "requested={ids_len} resolved={} with_photo={} elapsed_us={}",
                    photos.len(),
                    photos.values().filter(|photo| photo.is_some()).count(),
                    batch_started.elapsed().as_micros()
                ),
            );
        }
        if photos.is_empty() {
            if let Some(error) = request_error {
                return Err(error);
            }
        } else if let Some(error) = request_error {
            // Fotos ausentes silenciosas escondiam falhas de permissão ou de
            // rede: sem este log, o avatar simplesmente nunca aparecia.
            eprintln!(
                "[chat-avatar] photo batch partial failure requested={} resolved={} code={}",
                ids_len,
                photos.len(),
                error.code
            );
        }
        Ok(photos)
    }

    async fn fetch_bot_profile_photo(
        &self,
        image_url: &str,
        cache_account_id: Option<&str>,
        key: &str,
    ) -> (Option<String>, Option<String>) {
        let Ok(_permit) = CHAT_AVATAR_DOWNLOADS.acquire().await else {
            return (None, Some("download_permit_closed".into()));
        };
        let Some(url) = validated_bot_profile_image_url(image_url) else {
            return (None, Some("image_url_untrusted".into()));
        };
        let response = match self
            .media_http
            .get(url)
            .header("Accept", "image/png,image/jpeg,image/gif,image/webp")
            .send_traced()
            .await
        {
            Ok(response) => response,
            Err(_) => return (None, Some("image_request_failed".into())),
        };
        if !response.status().is_success() {
            return (
                None,
                Some(format!("image_http_{}", response.status().as_u16())),
            );
        }
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if !matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return (None, Some("image_content_type".into()));
        }
        let bytes = match read_bounded_media_body(response, CUSTOM_AVATAR_MAX_BYTES).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return (None, Some("image_body_missing".into())),
            Err(_) => return (None, Some("image_body_invalid".into())),
        };
        if bytes.is_empty() || !valid_avatar_image(&bytes) {
            return (None, Some("image_decode_invalid".into()));
        }
        match persist_fetched_avatar(cache_account_id, key, &mime, &bytes) {
            Some(photo) => (Some(photo), None),
            None => (None, Some("image_persist_failed".into())),
        }
    }

    pub(super) async fn current_user_photo_for_cache(
        &self,
        cache_account_id: Option<&str>,
        key: &str,
    ) -> Result<Option<String>, AppError> {
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "User.Read")
            .await
            .map_err(auth_app_error)?;
        graph_current_user_photo_for_cache(&self.http, &token, cache_account_id, key).await
    }

    /// Resolves the signed-in user's avatar independently from participant
    /// photo waves. If `/me/photo` has no image, use the directory-photo
    /// endpoint with the account's own ID as a fallback.
    pub async fn current_user_avatar_photo_for_account(
        &self,
        user_id: &str,
    ) -> Result<Option<String>, AppError> {
        let photo_key = profile_user_id(user_id);
        let primary = self
            .current_user_photo_for_cache(Some(user_id), &photo_key)
            .await;
        if matches!(&primary, Ok(Some(_))) {
            return primary;
        }
        if uuid::Uuid::parse_str(&photo_key).is_err() {
            return primary;
        }
        let fallback = async {
            let token = self
                .auth
                .access_token("https://graph.microsoft.com", PROFILE_PHOTO_SCOPE)
                .await
                .map_err(auth_app_error)?;
            graph_profile_photo_for_cache(&self.http, &token, &photo_key, Some(user_id)).await
        }
        .await;
        match fallback {
            Ok(Some(photo)) => Ok(Some(photo)),
            Ok(None) | Err(_) => primary,
        }
    }
}

pub fn is_meeting_conversation(item: &Conversation) -> bool {
    item.chat_type
        .chars()
        .filter(|character| !matches!(character, ' ' | '-' | '_'))
        .collect::<String>()
        .to_ascii_lowercase()
        == "meeting"
        || item.id.to_ascii_lowercase().starts_with("19:meeting_")
}

pub fn chat_custom_avatars_json(
    items: &[Conversation],
    photos: &HashMap<String, Option<String>>,
) -> String {
    let mut avatars = serde_json::Map::new();
    for item in items.iter().filter(|item| item.has_custom_avatar) {
        let key = format!("chat-avatar:{}", item.id.to_ascii_lowercase());
        if let Some(Some(photo)) = photos.get(&key) {
            avatars.insert(item.id.clone(), Value::String(photo.clone()));
        }
    }
    Value::Object(avatars).to_string()
}

pub fn conversations_json(items: &[Conversation]) -> String {
    serde_json::to_string(
        &items
            .iter()
            .map(|item| {
                let words = item.title.split_whitespace().collect::<Vec<_>>();
                let initials = words
                    .iter()
                    .take(2)
                    .filter_map(|word| word.chars().next())
                    .collect::<String>()
                    .to_uppercase();
                let meeting = is_meeting_conversation(item);
                let timestamp = item.last_message_at.as_deref().unwrap_or_default();
                let time = format_chat_list_time(if meeting && timestamp.is_empty() {
                    item.effective_activity_at.as_deref().unwrap_or_default()
                } else {
                    timestamp
                });
                let members_json = serde_json::to_string(
                    &item
                        .avatar_members
                        .iter()
                        .take(4)
                        .map(|member| {
                            json!({
                                "userId": member.user_id,
                                "displayName": member.display_name.as_deref().unwrap_or(""),
                            })
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap_or_else(|_| "[]".into());
                let profile_id = if item.chat_type == "oneOnOne" {
                    item.avatar_members
                        .first()
                        .map(|member| profile_user_id(&member.user_id))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let application_members = item
                    .avatar_members
                    .iter()
                    .filter(|member| {
                        member.identity_kind()
                            == crate::domain::message::ConversationParticipantKind::Application
                    })
                    .count();
                if crate::startup_trace::enabled() && application_members > 0 {
                    crate::startup_trace::event(
                        "chat.application_avatar_projection",
                        crate::startup_trace::generation(),
                        "chat-list",
                        &format!(
                            "type={} group={} roster_members={} application_members={application_members} profile_id_emitted={}",
                            item.chat_type,
                            item.chat_type != "oneOnOne",
                            item.avatar_members.len(),
                            !profile_id.is_empty()
                        ),
                    );
                }
                json!({
                    "chatId": item.id,
                    "title": item.title,
                    "preview": item.preview,
                    "initials": initials,
                    "tint": "#7772b4",
                    "time": time,
                    "unread": if item.is_unread == Some(true) { "1" } else { "" },
                    "unreadKnown": item.is_unread.is_some(),
                    "lastMessageAt": timestamp,
                    "lastReadAt": item.last_read_at.as_deref().unwrap_or(""),
                    "group": item.chat_type != "oneOnOne",
                    "muted": item.muted,
                    "section": "conversations",
                    "presence": "",
                    "draft": false,
                    "mention": item.is_mentioned,
                    "meeting": meeting,
                    "activeMeeting": item.is_active_meeting.unwrap_or(false),
                    "providerHidden": item.provider_hidden.unwrap_or(false),
                    "effectiveActivityAt": item.effective_activity_at.as_deref().unwrap_or(""),
                    "catalogOrder": item.catalog_order.unwrap_or(i64::MAX),
                    "hasCustomAvatar": item.has_custom_avatar,
                    "avatarPhotoMetadataKnown": item.avatar_photo_metadata_known,
                    "membersJson": members_json,
                    "profileId": profile_id
                })
            })
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".into())
}

pub(super) fn format_chat_list_time(timestamp: &str) -> String {
    let Some(instant) = crate::calendar_timezone::parse_provider_timestamp(timestamp) else {
        return String::new();
    };
    let local = instant.with_timezone(&chrono::Local);
    let now = Utc::now().with_timezone(&chrono::Local);
    if local.date_naive() == now.date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%d/%m").to_string()
    }
}

pub fn chat_profiles_for_members_json(
    members: &[ConversationParticipant],
    photos: &HashMap<String, Option<String>>,
) -> String {
    let mut profiles = serde_json::Map::new();
    for member in members {
        let user_id = profile_user_id(&member.user_id);
        let display_name = member
            .display_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("?");
        let initials = display_name
            .split_whitespace()
            .take(2)
            .filter_map(|word| word.chars().next())
            .collect::<String>()
            .to_uppercase();
        profiles.insert(
            user_id.clone(),
            json!({
                "id": user_id,
                "displayName": display_name,
                "initials": if initials.is_empty() { "?" } else { initials.as_str() },
                "tint": "#7772b4",
                "photo": photos.get(&user_id).and_then(|photo| photo.as_deref()).unwrap_or(""),
                "presence": "unknown"
            }),
        );
    }
    Value::Object(profiles).to_string()
}

pub fn chat_profile_photo_updates_json(photos: &HashMap<String, Option<String>>) -> String {
    let mut updates = serde_json::Map::new();
    for (id, photo) in photos {
        let Some(source) = photo.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let normalized_id = profile_user_id(id);
        if normalized_id.is_empty() {
            continue;
        }
        updates.insert(
            normalized_id.clone(),
            json!({
                "id": normalized_id,
                "photo": source,
            }),
        );
    }
    Value::Object(updates).to_string()
}

pub fn chat_profiles_json(
    items: &[Conversation],
    photos: &HashMap<String, Option<String>>,
) -> String {
    chat_profiles_json_with_current_user(items, photos, None)
}

pub fn chat_profiles_json_with_current_user(
    items: &[Conversation],
    photos: &HashMap<String, Option<String>>,
    current_user: Option<&CurrentUserProfile>,
) -> String {
    let mut profiles = serde_json::Map::new();
    for item in items {
        for member in item.avatar_members.iter().take(4) {
            let user_id = profile_user_id(&member.user_id);
            if profiles.contains_key(&user_id) {
                continue;
            }
            let display_name = member
                .display_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(&item.title);
            let initials = display_name
                .split_whitespace()
                .take(2)
                .filter_map(|word| word.chars().next())
                .collect::<String>()
                .to_uppercase();
            profiles.insert(
                user_id.clone(),
                json!({
                    "id": user_id,
                    "chatTitle": item.title,
                    "displayName": display_name,
                    "initials": if initials.is_empty() { "?" } else { initials.as_str() },
                    "tint": "#7772b4",
                    "photo": photos.get(&user_id).and_then(|photo| photo.as_deref()).unwrap_or(""),
                    "presence": "unknown"
                }),
            );
        }
    }

    if let Some(current_user) = current_user {
        let user_id = profile_user_id(&current_user.id);
        if uuid::Uuid::parse_str(&user_id).is_ok() {
            let display_name = current_user
                .display_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .or(current_user.user_principal_name.as_deref())
                .or(current_user.mail.as_deref())
                .unwrap_or("⟪i18n:top-bar.microsoftAccount⟫");
            let initials = display_name
                .split_whitespace()
                .take(2)
                .filter_map(|word| word.chars().next())
                .collect::<String>()
                .to_uppercase();
            profiles.insert(
                user_id.clone(),
                json!({
                    "id": user_id,
                    "chatTitle": display_name,
                    "displayName": display_name,
                    "initials": if initials.is_empty() { "?" } else { initials.as_str() },
                    "tint": "#7772b4",
                    "photo": photos.get(&user_id).and_then(|photo| photo.as_deref()).unwrap_or(""),
                    "presence": "unknown"
                }),
            );
        }
    }

    Value::Object(profiles).to_string()
}

pub fn presence_updates_json(
    snapshots: &[crate::infrastructure::local::database::CachedPresence],
) -> String {
    let mut updates = serde_json::Map::new();
    for snapshot in snapshots {
        let normalized = crate::domain::presence::normalize_presence(
            &snapshot.availability,
            snapshot.activity.as_deref(),
            snapshot.out_of_office,
        );
        updates.insert(
            profile_user_id(&snapshot.user_id),
            json!({
                "presence": normalized.state,
                "presenceActivity": snapshot.activity,
                "outOfOffice": normalized.out_of_office,
                "presenceObservedAt": snapshot.observed_at,
                "lastSeenAt": snapshot.last_seen_at
            }),
        );
    }
    Value::Object(updates).to_string()
}

/// Todos os ids de participantes com foto potencial, na ordem do catálogo
/// (conversas mais recentes primeiro) e sem o teto de 64. Usado apenas para
/// leituras locais: o cache do banco guarda as fotos já baixadas, e o Tauri
/// resolve qualquer avatar visível direto do banco, sem depender do lote de
/// hidratação remota. Manter a ordem do catálogo garante que o lote remoto
/// (64) priorize as linhas que aparecem primeiro na lista.
pub fn chat_avatar_ids_all(items: &[Conversation]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .flat_map(|item| item.avatar_members.iter().take(4))
        .map(|member| profile_user_id(&member.user_id))
        .filter(|id| uuid::Uuid::parse_str(id).is_ok() || valid_bot_profile_id(id))
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

pub fn chat_avatar_ids(items: &[Conversation]) -> Vec<String> {
    let mut ids = chat_avatar_ids_all(items);
    ids.truncate(64);
    ids
}

pub fn chat_avatar_ids_with_current_user(
    items: &[Conversation],
    current_user_id: Option<&str>,
) -> Vec<String> {
    let mut ids = chat_avatar_ids(items);
    let Some(current_user_id) = current_user_id
        .map(profile_user_id)
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
    else {
        return ids;
    };

    if !ids.contains(&current_user_id) {
        // Keep the signed-in user's photo in the bounded startup batch even
        // when the first page has more than 64 distinct participant IDs.
        if ids.len() >= 64 {
            ids.pop();
        }
        ids.push(current_user_id);
        ids.sort_unstable();
        ids.dedup();
    }
    ids
}

/// Collects every participant represented by a chat-list avatar for presence
/// lookup and live subscriptions. Photo hydration remains separately bounded
/// by `chat_avatar_ids`; presence endpoints already batch up to 650 IDs.
pub fn chat_presence_ids(items: &[Conversation]) -> Vec<String> {
    let mut ids = items
        .iter()
        .flat_map(|item| item.avatar_members.iter().take(4))
        .map(|member| profile_user_id(&member.user_id))
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub fn chat_presence_ids_with_current_user(
    items: &[Conversation],
    current_user_id: Option<&str>,
) -> Vec<String> {
    let mut ids = chat_presence_ids(items);
    if let Some(current_user_id) = current_user_id
        .map(profile_user_id)
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        && !ids.contains(&current_user_id)
    {
        ids.push(current_user_id);
        ids.sort_unstable();
    }
    ids
}

/// Chave de cache (banco/UI) para a foto de um usuário: MRI sem o prefixo
/// `8:orgid:`, minúscula. Exposta para o bootstrap local publicar as fotos
/// já persistidas sem depender do refresh remoto.
pub fn profile_photo_key(user_id: &str) -> String {
    profile_user_id(user_id)
}

pub(super) fn profile_user_id(user_id: &str) -> String {
    user_id
        .get(..8)
        .filter(|prefix| prefix.eq_ignore_ascii_case("8:orgid:"))
        .map(|_| &user_id[8..])
        .unwrap_or(user_id)
        .to_ascii_lowercase()
}

fn valid_bot_profile_id(user_id: &str) -> bool {
    let Some(bot_id) = user_id.strip_prefix("28:") else {
        return false;
    };
    !bot_id.is_empty()
        && bot_id.len() <= 256
        && bot_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn validated_bot_profile_image_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let trusted_host = host == "office.net"
        || host.ends_with(".office.net")
        || host == "microsoft.com"
        || host.ends_with(".microsoft.com");
    (url.scheme() == "https"
        && trusted_host
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.path() != "/")
        .then_some(url)
}

pub(super) async fn graph_profile_photo_for_cache(
    http: &reqwest::Client,
    token: &str,
    user_id: &str,
    cache_account_id: Option<&str>,
) -> Result<Option<String>, AppError> {
    let started = std::time::Instant::now();
    let trace = crate::startup_trace::enabled();
    let url = graph_user_photo_url(user_id, true)?;
    let mut response = http
        .get(url)
        .bearer_auth(token)
        .header("Origin", CHAT_SERVICE_ORIGIN)
        .timeout(std::time::Duration::from_secs(8))
        .send_traced()
        .await
        .map_err(|_| {
            AppError::new(
                "graph_connection",
                "Não foi possível consultar uma foto de participante.",
            )
        })?;
    let first_status = response.status();
    if trace {
        crate::startup_trace::event(
            "avatar.http",
            crate::startup_trace::generation(),
            "avatar-graph",
            &format!(
                "step=96x96 status={} elapsed_us={}",
                first_status.as_u16(),
                started.elapsed().as_micros()
            ),
        );
    }
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        let fallback = graph_user_photo_url(user_id, false)?;
        response = http
            .get(fallback)
            .bearer_auth(token)
            .header("Origin", CHAT_SERVICE_ORIGIN)
            .timeout(std::time::Duration::from_secs(8))
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "graph_connection",
                    "Não foi possível consultar a foto original do participante.",
                )
            })?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            if trace {
                crate::startup_trace::event(
                    "avatar.http",
                    crate::startup_trace::generation(),
                    "avatar-graph",
                    &format!(
                        "step=photo status=404 elapsed_us={}",
                        started.elapsed().as_micros()
                    ),
                );
            }
            return Ok(None);
        }
        if trace {
            crate::startup_trace::event(
                "avatar.http",
                crate::startup_trace::generation(),
                "avatar-graph",
                &format!(
                    "step=photo status={} elapsed_us={}",
                    response.status().as_u16(),
                    started.elapsed().as_micros()
                ),
            );
        }
    }
    if !response.status().is_success() {
        return Err(AppError::new(
            if response.status().as_u16() == 403 {
                "graph_forbidden"
            } else if response.status().as_u16() == 401 {
                "auth_required"
            } else {
                "graph_request_failed"
            },
            format!(
                "Microsoft Graph respondeu HTTP {} ao consultar uma foto.",
                response.status().as_u16()
            ),
        ));
    }
    graph_photo_persisted(response, cache_account_id, &profile_user_id(user_id)).await
}

pub(super) async fn graph_current_user_photo_for_cache(
    http: &reqwest::Client,
    token: &str,
    cache_account_id: Option<&str>,
    key: &str,
) -> Result<Option<String>, AppError> {
    let url = graph_current_user_photo_url()?;
    let response = http
        .get(url)
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(8))
        .send_traced()
        .await
        .map_err(|_| {
            AppError::new(
                "graph_connection",
                "Não foi possível consultar a foto da conta atual.",
            )
        })?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(AppError::new(
            if response.status().as_u16() == 403 {
                "graph_forbidden"
            } else if response.status().as_u16() == 401 {
                "auth_required"
            } else {
                "graph_request_failed"
            },
            format!(
                "Microsoft Graph respondeu HTTP {} ao consultar a foto da conta.",
                response.status().as_u16()
            ),
        ));
    }
    graph_photo_persisted(response, cache_account_id, key).await
}

pub(super) async fn graph_photo_persisted(
    response: reqwest::Response,
    cache_account_id: Option<&str>,
    key: &str,
) -> Result<Option<String>, AppError> {
    let Some(mime) = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
    else {
        return Ok(None);
    };
    let mime = match mime.as_str() {
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/png" => "image/png",
        "image/webp" => "image/webp",
        "image/gif" => "image/gif",
        _ => return Ok(None),
    };
    let Some(bytes) = read_bounded_media_body(response, PROFILE_PHOTO_LIMIT)
        .await
        .map_err(|_| {
            AppError::new(
                "graph_response_invalid",
                "A resposta da foto de perfil não pôde ser lida.",
            )
        })?
    else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(persist_fetched_avatar(cache_account_id, key, mime, &bytes))
}

fn persist_fetched_avatar(
    cache_account_id: Option<&str>,
    key: &str,
    mime: &str,
    bytes: &[u8],
) -> Option<String> {
    if let Some(account_id) = cache_account_id.filter(|id| !id.trim().is_empty())
        && !key.trim().is_empty()
        && let Ok(file_url) = crate::infrastructure::local::avatar_cache::save_avatar_bytes_to_disk(
            account_id, key, mime, bytes,
        )
    {
        return Some(file_url);
    }
    if let Some((prepared, ext)) =
        crate::infrastructure::local::avatar_cache::prepare_avatar_disk_bytes(mime, bytes)
    {
        let prepared_mime = match ext {
            "png" => "image/png",
            "jpg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => mime,
        };
        return Some(avatar_data_url(prepared_mime, &prepared));
    }
    Some(avatar_data_url(mime, bytes))
}

fn avatar_data_url(mime: &str, bytes: &[u8]) -> String {
    let mut url = String::with_capacity(13 + mime.len() + 4 * bytes.len().div_ceil(3));
    url.push_str("data:");
    url.push_str(mime);
    url.push_str(";base64,");
    BASE64.encode_string(bytes, &mut url);
    url
}

pub(super) fn graph_current_user_photo_url() -> Result<Url, AppError> {
    Url::parse(&format!("{GRAPH_ROOT}/me/photo/$value"))
        .map_err(|_| AppError::new("graph_url", "O endereço da foto da conta é inválido."))
}

pub(super) fn graph_user_photo_url(user_id: &str, rendition: bool) -> Result<Url, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/"))
        .map_err(|_| AppError::new("graph_url", "O endereço da foto de perfil é inválido."))?;
    let mut segments = url
        .path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço da foto de perfil é inválido."))?;
    segments.pop_if_empty().push("users").push(user_id);
    if rendition {
        segments.push("photos").push("96x96");
    } else {
        segments.push("photo");
    }
    segments.push("$value");
    drop(segments);
    Ok(url)
}

pub(super) fn validated_chat_avatar_url(reference: &str) -> Result<Url, AppError> {
    let value = reference.trim().strip_prefix("URL@").ok_or_else(|| {
        AppError::new(
            "chat_avatar_invalid",
            "A referência da foto do chat é inválida.",
        )
    })?;
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "A referência da foto do chat é inválida.",
        ));
    }
    let url = Url::parse(value).map_err(|_| {
        AppError::new(
            "chat_avatar_invalid",
            "A referência da foto do chat é inválida.",
        )
    })?;
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let segments = url
        .path()
        .trim_start_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    let valid_id = segments.get(2).is_some_and(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    let valid_view = segments.get(4).is_some_and(|view| {
        !view.is_empty()
            && view.len() <= 64
            && view
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    });
    if url.scheme() != "https"
        || !(host.ends_with(".asyncgw.teams.microsoft.com") || host.ends_with(".asm.skype.com"))
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || segments.len() != 5
        || segments[0] != "v1"
        || segments[1] != "objects"
        || segments[3] != "views"
        || !valid_id
        || !valid_view
    {
        return Err(AppError::new(
            "chat_avatar_invalid",
            "A referência da foto não pertence ao serviço de mídia do Teams.",
        ));
    }
    Ok(url)
}

pub(super) fn valid_avatar_image(bytes: &[u8]) -> bool {
    avatar_image_mime(bytes).is_some()
}

fn avatar_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

#[cfg(test)]
mod presence_update_tests {
    use super::presence_updates_json;
    use crate::infrastructure::local::database::CachedPresence;

    #[test]
    fn realtime_payload_normalizes_presence_and_keeps_snapshot_metadata() {
        let updates = [
            CachedPresence {
                user_id: "8:orgid:BusyUser".into(),
                availability: "Busy".into(),
                activity: Some("InACall".into()),
                out_of_office: false,
                observed_at: 1234,
                last_seen_at: Some(1200),
            },
            CachedPresence {
                user_id: "8:orgid:AwayUser".into(),
                availability: "BusyIdle".into(),
                activity: Some("BusyIdle".into()),
                out_of_office: false,
                observed_at: 4567,
                last_seen_at: None,
            },
        ];
        let payload: serde_json::Value =
            serde_json::from_str(&presence_updates_json(&updates)).expect("valid presence JSON");

        assert_eq!(payload["busyuser"]["presence"], "in-call");
        assert_eq!(payload["busyuser"]["presenceActivity"], "InACall");
        assert_eq!(payload["busyuser"]["presenceObservedAt"], 1234);
        assert_eq!(payload["busyuser"]["lastSeenAt"], 1200);
        assert_eq!(payload["awayuser"]["presence"], "away");
        assert_eq!(payload["awayuser"]["outOfOffice"], false);
        assert!(payload["awayuser"]["lastSeenAt"].is_null());
    }
}
