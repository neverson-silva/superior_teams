use super::{message_media::read_bounded_media_body, *};

const CUSTOM_AVATAR_MAX_BYTES: usize = 8 * 1024 * 1024;

impl StartupData {
    /// Loads the same 96x96 Graph profile photos requested by the Tauri chat
    /// list, with bounded concurrency. Missing/unsupported photos are cached
    /// as `None` by the caller so an absent photo does not trigger every launch.
    pub async fn chat_custom_avatar_photos(
        &self,
        items: &[Conversation],
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        use futures_util::StreamExt;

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
        let fetched = futures_util::stream::iter(candidates)
            .map(|(chat_id, reference)| {
                let startup_data = self.clone();
                async move {
                    (
                        chat_id,
                        startup_data.fetch_custom_avatar_photo(&reference).await,
                    )
                }
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        Ok(fetched.into_iter().collect())
    }

    async fn fetch_custom_avatar_photo(&self, reference: &str) -> Option<String> {
        let _permit = CHAT_AVATAR_DOWNLOADS.acquire().await.ok()?;
        let url = validated_chat_avatar_url(reference).ok()?;
        let mut token = self.teams_media_token(false).await.ok()?;
        let mut response = self.request_teams_media_image(&url, &token).await.ok()?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            token = self.teams_media_token(true).await.ok()?;
            response = self.request_teams_media_image(&url, &token).await.ok()?;
        }
        if !response.status().is_success() {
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
        if !matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return None;
        }
        let bytes = read_bounded_media_body(response, CUSTOM_AVATAR_MAX_BYTES)
            .await
            .ok()??;
        if bytes.is_empty() || !valid_avatar_image(&bytes) {
            return None;
        }
        Some(avatar_data_url(&mime, &bytes))
    }

    pub async fn chat_avatar_photos(
        &self,
        user_ids: Vec<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        self.chat_avatar_photos_for_account(user_ids, None).await
    }

    pub async fn chat_avatar_photos_for_account(
        &self,
        user_ids: Vec<String>,
        current_user_id: Option<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        let _permit = CHAT_PROFILE_PHOTO_REQUESTS.acquire().await.map_err(|_| {
            AppError::new(
                "chat_avatar_unavailable",
                "Não foi possível iniciar a consulta das fotos dos participantes.",
            )
        })?;
        let batch_started = std::time::Instant::now();
        let mut ids = user_ids
            .into_iter()
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .map(|id| id.to_ascii_lowercase())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        ids.truncate(64);
        let ids_len = ids.len();

        let current_user_id = current_user_id
            .map(|id| profile_user_id(&id))
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
            .filter(|id| ids.contains(id));
        if let Some(current_user_id) = current_user_id.as_ref() {
            ids.retain(|id| id != current_user_id);
        }

        if ids.is_empty() && current_user_id.is_none() {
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

        let mut tasks = tokio::task::JoinSet::new();
        if let Some(id) = current_user_id {
            let startup_data = self.clone();
            let http = self.http.clone();
            let fallback_token = token.clone();
            tasks.spawn(async move {
                let primary_result = startup_data.current_user_photo().await;
                let result = if matches!(&primary_result, Ok(Some(_))) {
                    primary_result
                } else if let Some(fallback_token) = fallback_token {
                    match graph_profile_photo(&http, &fallback_token, &id).await {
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
                    tasks.spawn(async move {
                        (id.clone(), graph_profile_photo(&http, &token, &id).await)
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
                tasks.spawn(
                    async move { (id.clone(), graph_profile_photo(&http, &token, &id).await) },
                );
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

    pub(super) async fn current_user_photo(&self) -> Result<Option<String>, AppError> {
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "User.Read")
            .await
            .map_err(auth_app_error)?;
        graph_current_user_photo(&self.http, &token).await
    }

    /// Resolves the signed-in user's avatar independently from participant
    /// photo waves. If `/me/photo` has no image, use the directory-photo
    /// endpoint with the account's own ID as a fallback.
    pub async fn current_user_avatar_photo_for_account(
        &self,
        user_id: &str,
    ) -> Result<Option<String>, AppError> {
        let primary = self.current_user_photo().await;
        if matches!(&primary, Ok(Some(_))) {
            return primary;
        }
        let user_id = profile_user_id(user_id);
        if uuid::Uuid::parse_str(&user_id).is_err() {
            return primary;
        }
        let fallback = async {
            let token = self
                .auth
                .access_token("https://graph.microsoft.com", PROFILE_PHOTO_SCOPE)
                .await
                .map_err(auth_app_error)?;
            graph_profile_photo(&self.http, &token, &user_id).await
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
                    "group": item.chat_type != "oneOnOne",
                    "muted": item.muted,
                    "section": "conversations",
                    "presence": "",
                    "draft": false,
                    "mention": false,
                    "meeting": meeting,
                    "activeMeeting": item.is_active_meeting.unwrap_or(false),
                    "effectiveActivityAt": item.effective_activity_at.as_deref().unwrap_or(""),
                    "catalogOrder": item.catalog_order.unwrap_or(i64::MAX),
                    "hasCustomAvatar": item.has_custom_avatar,
                    "avatarPhotoMetadataKnown": item.avatar_photo_metadata_known,
                    "membersJson": members_json,
                    "typingNames": "",
                    "profileId": profile_id
                })
            })
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".into())
}

pub(super) fn format_chat_list_time(timestamp: &str) -> String {
    let Some(instant) = DateTime::parse_from_rfc3339(timestamp).ok() else {
        return String::new();
    };
    let zone = crate::calendar_timezone::device_time_zone();
    let local = instant.with_timezone(&zone);
    let now = Utc::now().with_timezone(&zone);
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
        let availability = snapshot.availability.trim().to_ascii_lowercase();
        let activity = snapshot
            .activity
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let has_out_of_office =
            snapshot.out_of_office || availability == "outofoffice" || activity == "outofoffice";
        let in_call = matches!(availability.as_str(), "inacall" | "inconferencecall")
            || matches!(activity.as_str(), "inacall" | "inconferencecall");
        let presence = if has_out_of_office {
            if in_call {
                "out-of-office-in-call"
            } else if availability == "available" || activity == "available" {
                "out-of-office-available"
            } else {
                "out-of-office"
            }
        } else if in_call {
            "in-call"
        } else if availability == "inameeting" || activity == "inameeting" {
            "in-meeting"
        } else if availability == "presenting" || activity == "presenting" {
            "presenting"
        } else if availability == "focusing" || activity == "focusing" {
            "focusing"
        } else if availability == "berightback" || activity == "berightback" {
            "be-right-back"
        } else if availability == "away" || activity == "away" {
            "away"
        } else if matches!(availability.as_str(), "availableidle" | "inactive")
            || matches!(activity.as_str(), "availableidle" | "inactive")
        {
            if availability == "inactive" || activity == "inactive" {
                "inactive"
            } else {
                "available-idle"
            }
        } else if matches!(availability.as_str(), "busy" | "busyidle")
            || matches!(activity.as_str(), "busy" | "busyidle")
        {
            "busy"
        } else if matches!(
            availability.as_str(),
            "donotdisturb" | "urgentinterruptionsonly"
        ) || activity == "donotdisturb"
        {
            "dnd"
        } else if availability == "offline" || activity == "offline" {
            if availability == "offwork" || activity == "offwork" {
                "appear-offline"
            } else {
                "offline"
            }
        } else if availability == "offwork" || activity == "offwork" {
            "appear-offline"
        } else if availability == "available" || activity == "available" {
            "online"
        } else {
            "unknown"
        };
        updates.insert(
            profile_user_id(&snapshot.user_id),
            json!({
                "presence": presence,
                "presenceActivity": snapshot.activity,
                "outOfOffice": has_out_of_office,
                "presenceObservedAt": snapshot.observed_at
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
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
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

pub(super) async fn graph_profile_photo(
    http: &reqwest::Client,
    token: &str,
    user_id: &str,
) -> Result<Option<String>, AppError> {
    let started = std::time::Instant::now();
    let trace = crate::startup_trace::enabled();
    let url = graph_user_photo_url(user_id, true)?;
    let mut response = http
        .get(url)
        .bearer_auth(token)
        .header("Origin", CHAT_SERVICE_ORIGIN)
        .timeout(std::time::Duration::from_secs(8))
        .send()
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
            .send()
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
    graph_photo_data_url(response).await
}

pub(super) async fn graph_current_user_photo(
    http: &reqwest::Client,
    token: &str,
) -> Result<Option<String>, AppError> {
    let url = graph_current_user_photo_url()?;
    let response = http
        .get(url)
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(8))
        .send()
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
    graph_photo_data_url(response).await
}

pub(super) async fn graph_photo_data_url(
    response: reqwest::Response,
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
    Ok(Some(avatar_data_url(mime, &bytes)))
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
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || (bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}
