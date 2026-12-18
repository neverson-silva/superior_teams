use super::*;
use crate::startup_trace::TraceHttpRequest as _;
use serde_json::json;

#[derive(Clone, Debug)]
pub(crate) struct ComposerGif {
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) preview_url: String,
}

impl StartupData {
    pub(crate) async fn search_composer_gifs(
        &self,
        query: &str,
        language: &str,
        stickers: bool,
    ) -> Result<Vec<ComposerGif>, AppError> {
        let query = query.trim();
        let language = language.trim().to_ascii_lowercase();
        if query.len() > 128
            || query.chars().any(char::is_control)
            || language.len() > 16
            || !language
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(AppError::new(
                "composer_gif_query_invalid",
                "A busca de GIF não é válida.",
            ));
        }
        let region = self
            .authz_cache
            .get(&self.auth)
            .await
            .map_err(|_| {
                AppError::new(
                    "composer_gif_region",
                    "Não foi possível localizar o serviço de GIFs.",
                )
            })?
            .mt_region;
        if region.is_empty()
            || region.len() > 24
            || !region
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(AppError::new(
                "composer_gif_region",
                "A região do serviço de GIFs é inválida.",
            ));
        }
        let url = format!(
            "https://teams.cloud.microsoft/api/mt/{region}/beta/commands/com.microsoft.teamspace.inputextension.giphy/execute?version=1.0"
        );
        let service_query = if stickers {
            format!("sticker {query}").trim().to_owned()
        } else {
            query.to_owned()
        };
        let payload = json!([
            {"name": "query", "value": service_query},
            {"name": "rating", "value": "g"},
            {"name": "limit", "value": "27"},
            {"name": "lang", "value": language},
        ]);
        let result = self.post_composer_gif_search(&url, payload).await?;
        let rows = result
            .pointer("/result/0/result")
            .and_then(Value::as_array)
            .or_else(|| result.pointer("/result/result").and_then(Value::as_array))
            .or_else(|| result.get("result").and_then(Value::as_array));
        let Some(rows) = rows else {
            return Ok(Vec::new());
        };
        let gifs = rows
            .iter()
            .filter_map(|row| {
                let compose_value = row.get("composeValue").and_then(Value::as_str);
                let empty_field_values = Value::Null;
                let field_values = row.get("fieldValues").unwrap_or(&empty_field_values);
                let url = compose_value.and_then(first_giphy_url).or_else(|| {
                    first_named_giphy_url(
                        field_values,
                        &[
                            "gifUrl",
                            "contentUrl",
                            "imageUrl",
                            "url",
                            "imageFW",
                            "previewImageFW",
                        ],
                    )
                })?;
                let preview_url = first_named_giphy_url(
                    field_values,
                    &[
                        "previewImageFW",
                        "previewImageUrl",
                        "thumbnailUrl",
                        "imageFW",
                    ],
                )
                .unwrap_or_else(|| url.clone());
                Some(ComposerGif {
                    title: row
                        .get("title")
                        .or_else(|| field_values.get("title"))
                        .and_then(Value::as_str)
                        .filter(|title| !title.trim().is_empty())
                        .unwrap_or("GIF")
                        .chars()
                        .take(120)
                        .collect(),
                    url,
                    preview_url,
                })
            })
            .take(27)
            .collect();
        Ok(gifs)
    }

    async fn post_composer_gif_search(&self, url: &str, payload: Value) -> Result<Value, AppError> {
        let mut token = self
            .auth
            .access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let mut response = self
            .http
            .post(url)
            .bearer_auth(&token)
            .header("Origin", CHAT_SERVICE_ORIGIN)
            .header("Accept", "application/json")
            .json(&payload)
            .send_traced()
            .await
            .map_err(|_| AppError::new("connection_lost", "Não foi possível buscar GIFs."))?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            token = self
                .auth
                .refresh_access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
                .await
                .map_err(auth_app_error)?;
            response = self
                .http
                .post(url)
                .bearer_auth(token)
                .header("Origin", CHAT_SERVICE_ORIGIN)
                .header("Accept", "application/json")
                .json(&payload)
                .send_traced()
                .await
                .map_err(|_| AppError::new("connection_lost", "Não foi possível buscar GIFs."))?;
        }
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if status == reqwest::StatusCode::FORBIDDEN {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                "composer_gif_disabled",
                "A política da organização não permite pesquisar GIFs.",
            ));
        }
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                if status == reqwest::StatusCode::UNAUTHORIZED {
                    "auth_required"
                } else {
                    "composer_gif_search_failed"
                },
                format!("Não foi possível buscar GIFs: HTTP {}.", status.as_u16()),
            ));
        }
        if body.get("error").is_some_and(|error| !error.is_null()) {
            return Err(AppError::new(
                "composer_gif_search_failed",
                "O serviço não retornou resultados de GIF.",
            ));
        }
        Ok(body)
    }

    pub async fn schedule_chat_message(
        &self,
        chat_id: &str,
        body: &str,
        send_at_ms: i64,
        display_name: &str,
    ) -> Result<(), AppError> {
        if chat_id.trim().is_empty()
            || chat_id.starts_with("local:")
            || chat_id.starts_with("team-channel:")
            || chat_id.len() > 512
            || chat_id.chars().any(char::is_control)
            || display_name.len() > 256
            || display_name.chars().any(char::is_control)
            || body.trim().is_empty()
            || body.len() > crate::domain::message_content::MAX_MESSAGE_CONTENT_BYTES
            || send_at_ms <= chrono::Utc::now().timestamp_millis()
            || send_at_ms > (chrono::Utc::now() + chrono::Duration::days(365)).timestamp_millis()
        {
            return Err(AppError::new(
                "scheduled_message_invalid",
                "A mensagem ou o horário de envio programado não é válido.",
            ));
        }
        let blocks = crate::domain::message_content::compose_markdown_blocks(body);
        let html = render_compose_blocks_html(&blocks);
        let client_message_id = uuid::Uuid::new_v4().to_string();
        let message = json!({
            "content": html,
            "messagetype": "RichText/Html",
            "contenttype": "text",
            "clientmessageid": client_message_id,
            "imdisplayname": display_name,
            "properties": {},
        });
        let payload = json!({
            "draftDetails": {"sendAt": send_at_ms.to_string()},
            "draftType": "ScheduledDraft",
            "innerThreadId": chat_id,
            "message": message,
        });
        let url = CHAT_SERVICE_ROOT.replace("/users/ME/conversations", "/users/ME/drafts");
        self.send_chat_service_json(
            reqwest::Method::POST,
            &url,
            Some(payload),
            "agendar o envio da mensagem",
        )
        .await?;
        Ok(())
    }

    pub(super) async fn patch_chat_message_body(
        &self,
        chat_id: &str,
        message_id: &str,
        body: &str,
    ) -> Result<(), AppError> {
        let url = format!(
            "{GRAPH_ROOT}/chats/{}/messages/{}",
            urlencoding_segment(chat_id),
            urlencoding_segment(message_id),
        );
        let blocks = crate::domain::message_content::compose_markdown_blocks(body);
        let html = render_compose_blocks_html(&blocks);
        self.send_chat_message_write(
            reqwest::Method::PATCH,
            &url,
            Some(json!({"body": {"contentType": "html", "content": html}})),
            "atualizar a mensagem",
        )
        .await
    }

    pub(super) async fn soft_remove_chat_message(
        &self,
        user_id: &str,
        chat_id: &str,
        message_id: &str,
    ) -> Result<(), AppError> {
        let url = format!(
            "{GRAPH_ROOT}/users/{}/chats/{}/messages/{}/softDelete",
            urlencoding_segment(user_id),
            urlencoding_segment(chat_id),
            urlencoding_segment(message_id),
        );
        self.send_chat_message_write(reqwest::Method::POST, &url, None, "excluir a mensagem")
            .await
    }

    pub(super) async fn change_chat_message_reaction(
        &self,
        chat_id: &str,
        message_id: &str,
        reaction_type: &str,
        remove: bool,
    ) -> Result<(), AppError> {
        if chat_id.trim().is_empty()
            || chat_id.starts_with("local:")
            || chat_id.starts_with("team-channel:")
            || chat_id.len() > 512
            || chat_id.chars().any(char::is_control)
            || message_id.trim().is_empty()
            || message_id.len() > 512
            || message_id.chars().any(char::is_control)
            || emojis::get(reaction_type).is_none()
        {
            return Err(AppError::new(
                "chat_message_reaction_invalid",
                "A reação ou a mensagem selecionada não é válida.",
            ));
        }

        let action = if remove {
            "unsetReaction"
        } else {
            "setReaction"
        };
        let url = format!(
            "{GRAPH_ROOT}/chats/{}/messages/{}/{action}",
            urlencoding_segment(chat_id),
            urlencoding_segment(message_id),
        );
        self.send_chat_message_write(
            reqwest::Method::POST,
            &url,
            Some(json!({ "reactionType": reaction_type })),
            if remove {
                "remover a reação"
            } else {
                "adicionar a reação"
            },
        )
        .await
    }

    async fn send_chat_message_write(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<Value>,
        action: &str,
    ) -> Result<(), AppError> {
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "Chat.ReadWrite")
            .await
            .map_err(auth_app_error)?;
        let mut request = self
            .http
            .request(method, url)
            .bearer_auth(token)
            .header("Accept", "application/json");
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|_| AppError::new("connection_lost", "Não foi possível conectar ao Teams."))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        self.auth.note_unrecovered_auth_status(status);
        let details = response.json::<Value>().await.ok();
        let code = details
            .as_ref()
            .and_then(|value| value.pointer("/error/code"))
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        Err(AppError::new(
            if status.as_u16() == 401 {
                "auth_required"
            } else if status.as_u16() == 403 {
                "graph_forbidden"
            } else {
                "graph_request_failed"
            },
            format!(
                "Microsoft Graph respondeu HTTP {} ({code}) ao {action}.",
                status.as_u16()
            ),
        ))
    }

    pub(super) async fn send_graph_file_message(
        &self,
        chat_id: &str,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
        progress: Option<crate::application::message_remote::MessageUploadProgress>,
        cancel: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> Result<Message, AppError> {
        let mut html = String::new();
        let mut body_parts = Vec::new();
        let mut domain_blocks = Vec::new();
        let mut files_to_upload = Vec::new();
        let mut total_bytes = 0usize;
        for block in blocks {
            match block {
                OutgoingBlock::Text { text, mentions } => {
                    if !mentions.is_empty() {
                        return Err(AppError::new(
                            "message_mention_file_unsupported",
                            "Envie menções e arquivos em mensagens separadas.",
                        ));
                    }
                    if text.trim().is_empty() {
                        continue;
                    }
                    total_bytes = total_bytes.saturating_add(text.len());
                    body_parts.push(text.clone());
                    let parsed = crate::domain::message_content::compose_markdown_blocks(&text);
                    html.push_str(&render_compose_blocks_html(&parsed));
                    domain_blocks.extend(parsed);
                }
                OutgoingBlock::Code { language, code } => {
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
                    total_bytes = total_bytes.saturating_add(code.len());
                    html.push_str("<pre><code class=\"language-");
                    html.push_str(&escape_graph_html(&language));
                    html.push_str("\">");
                    html.push_str(&escape_graph_html(&code).replace('\n', "<br>"));
                    html.push_str("</code></pre>");
                    body_parts.push("⟪i18n:chat-preview.codeBlock⟫".to_owned());
                    domain_blocks.push(MessageBlock::Code {
                        language: language.to_ascii_lowercase(),
                        code,
                    });
                }
                OutgoingBlock::File { path, name } => {
                    let name = name.trim();
                    if path.trim().is_empty()
                        || path.len() > 4096
                        || path.chars().any(char::is_control)
                    {
                        return Err(AppError::new(
                            "chat_file_path",
                            "O caminho do arquivo selecionado é inválido.",
                        ));
                    }
                    if name.is_empty()
                        || name.chars().count() > 255
                        || name.chars().any(|ch| {
                            ch.is_control()
                                || matches!(
                                    ch,
                                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                                )
                        })
                    {
                        return Err(AppError::new(
                            "chat_file_name",
                            "O nome do arquivo é inválido.",
                        ));
                    }
                    body_parts.push(format!("📎 {name}"));
                    files_to_upload.push((path, name.to_owned()));
                }
                OutgoingBlock::Image { .. } => {
                    return Err(AppError::new(
                        "chat_file_image_mixed",
                        "Envie imagens e arquivos em mensagens separadas.",
                    ));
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
                    total_bytes = total_bytes.saturating_add(
                        message_id.len() + sender_name.len() + time.len() + preview.len(),
                    );
                    html.push_str("<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"");
                    html.push_str(&escape_graph_html(&message_id));
                    html.push_str("\"><strong itemprop=\"mri\">");
                    html.push_str(&escape_graph_html(&sender_name));
                    html.push_str("</strong><span itemprop=\"time\">");
                    html.push_str(&escape_graph_html(&time));
                    html.push_str("</span><p itemprop=\"preview\">");
                    html.push_str(&escape_graph_html(&preview).replace('\n', "<br>"));
                    html.push_str("</p></blockquote>");
                    body_parts.push(format!("{sender_name}: {preview}"));
                    domain_blocks.push(MessageBlock::Quote {
                        message_id,
                        sender_name: Some(sender_name),
                        time: Some(time),
                        preview,
                        media: Vec::new(),
                    });
                }
            }
        }
        if files_to_upload.is_empty() || total_bytes > 8 * 1024 * 1024 {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem está vazia ou excede o tamanho permitido.",
            ));
        }

        let profile: GraphProfile = self
            .get_json(
                "/me?$select=id,displayName,mail,userPrincipalName",
                "User.Read",
            )
            .await?;
        let member_path = format!("/chats/{}/members", urlencoding_segment(chat_id));
        let mut member_url = Some(format!("{GRAPH_ROOT}{member_path}?$top=50"));
        let mut member_pages = HashSet::new();
        let mut member_rows = Vec::new();
        while let Some(url) = member_url.take() {
            if !member_pages.insert(url.clone()) || member_pages.len() > 20 {
                return Err(AppError::new(
                    "graph_cursor_invalid",
                    "A paginação dos participantes do chat é inválida.",
                ));
            }
            let page: ODataPage<GraphChatMember> = self.get_json(&url, "Chat.ReadBasic").await?;
            member_rows.extend(page.value);
            member_url = match page.next_link {
                Some(cursor) => {
                    validate_graph_cursor(&cursor, &member_path)?;
                    Some(cursor)
                }
                None => None,
            };
        }
        let mut recipients = member_rows
            .into_iter()
            .filter_map(|member| member.user_id)
            .filter(|id| !same_user(id, &profile.id))
            .collect::<Vec<_>>();
        recipients.sort_unstable();
        recipients.dedup_by(|left, right| same_user(left, right));

        let mut uploaded = Vec::with_capacity(files_to_upload.len());
        for (index, (path, name)) in files_to_upload.into_iter().enumerate() {
            let file_progress = progress.as_ref().map(|progress| {
                let progress = Arc::clone(progress);
                Arc::new(move |loaded, total| progress(index, loaded, total))
                    as Arc<dyn Fn(u64, u64) + Send + Sync>
            });
            match self
                .upload_chat_file(&path, &name, file_progress, cancel.clone())
                .await
            {
                Ok(file) => uploaded.push(file),
                Err(error) => {
                    for file in &uploaded {
                        let _ = self.delete_chat_file(file).await;
                    }
                    return Err(error);
                }
            }
        }
        if cancel.as_ref().is_some_and(|cancel| *cancel.borrow()) {
            for file in &uploaded {
                let _ = self.delete_chat_file(file).await;
            }
            return Err(AppError::new(
                "chat_file_upload_cancelled",
                "O envio do arquivo foi cancelado.",
            ));
        }
        for file in &uploaded {
            if let Err(error) = self.share_chat_file(file, &recipients).await {
                for uploaded_file in &uploaded {
                    let _ = self.delete_chat_file(uploaded_file).await;
                }
                return Err(error);
            }
        }
        let properties = teams_file_properties(&uploaded);
        if cancel.as_ref().is_some_and(|cancel| *cancel.borrow()) {
            for file in &uploaded {
                let _ = self.delete_chat_file(file).await;
            }
            return Err(AppError::new(
                "chat_file_upload_cancelled",
                "O envio do arquivo foi cancelado.",
            ));
        }
        let current_user_author = profile
            .display_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .or(profile.mail.as_deref())
            .or(profile.user_principal_name.as_deref())
            .unwrap_or_default()
            .to_owned();
        let message_id = match self
            .post_chat_file_message(
                chat_id,
                &html,
                &current_user_author,
                &properties,
                is_important,
            )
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
            .and_then(chrono::DateTime::<Utc>::from_timestamp_millis)
            .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true))
            .unwrap_or_else(|| Utc::now().to_rfc3339());
        let mut message = Message::pending(
            message_id,
            chat_id.to_owned(),
            "⟪i18n:chat-preview.you⟫".into(),
            body_parts.join("\n"),
        );
        message.sender_id = Some(profile.id);
        message.created_at = created_at;
        message.delivery_state = "sent".into();
        message.is_important = is_important;
        message.content.blocks = domain_blocks;
        message.content.attachments = teams_file_attachments(&uploaded);
        Ok(message)
    }

    pub(super) async fn graph_json_request(
        &self,
        method: reqwest::Method,
        url: &str,
        scope: &str,
        body: Option<Value>,
    ) -> Result<(reqwest::StatusCode, Value), AppError> {
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", scope)
            .await
            .map_err(auth_app_error)?;
        let mut request = self
            .http
            .request(method, url)
            .bearer_auth(token)
            .header("Accept", "application/json");
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(|_| {
            AppError::new(
                "connection_lost",
                "Não foi possível conectar ao Microsoft Graph.",
            )
        })?;
        let status = response.status();
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(graph_http_error(response, "compartilhar o arquivo").await);
        }
        Ok((status, response.json().await.unwrap_or(Value::Null)))
    }

    pub(super) async fn post_chat_file_message(
        &self,
        chat_id: &str,
        html: &str,
        display_name: &str,
        file_properties: &Value,
        is_important: bool,
    ) -> Result<String, AppError> {
        let url = chat_service_messages_route(chat_id)?;
        let properties = json!({"importance":if is_important {"high"} else {""},"links":"[]","mentions":"[]","onbehalfof":null,"files":file_properties.to_string(),"qtdMsgs":"[]","formatVariant":"TEAMS"});
        let payload = json!({"clientmessageid":uuid::Uuid::new_v4().to_string(),"content":html,"messagetype":"RichText/Html","contenttype":"text","imdisplayname":display_name,"amsreferences":[],"properties":properties});
        let value = self
            .post_chat_service_json(&url, payload, "enviar uma mensagem com arquivo")
            .await?;
        value
            .get("OriginalArrivalTime")
            .and_then(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_i64().map(|n| n.to_string()))
            })
            .filter(|value| value.parse::<i64>().is_ok())
            .ok_or_else(|| {
                AppError::new(
                    "teams_message_response",
                    "O Teams não confirmou o envio da mensagem com arquivo.",
                )
            })
    }

    pub(super) async fn send_graph_text(
        &self,
        chat_id: &str,
        blocks: Vec<OutgoingBlock>,
        is_important: bool,
    ) -> Result<Message, AppError> {
        if chat_id.trim().is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "invalid_chat_id",
                "O identificador da conversa é inválido.",
            ));
        }
        let mut html = String::new();
        let mut plain = String::new();
        let mut hosted_contents = Vec::new();
        let mentions_present = blocks.iter().any(
            |block| matches!(block, OutgoingBlock::Text { mentions, .. } if !mentions.is_empty()),
        );
        let mention_members = if mentions_present {
            MessageRemote::chat_members(self, chat_id.to_owned()).await?
        } else {
            Vec::new()
        };
        let mut graph_mentions = Vec::new();
        let mut domain_blocks = Vec::new();
        let mut total_bytes = 0usize;
        for block in blocks {
            match block {
                OutgoingBlock::Text { text, mentions } => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    total_bytes = total_bytes.saturating_add(text.len());
                    if !plain.is_empty() {
                        plain.push('\n');
                    }
                    plain.push_str(&text);
                    if mentions.is_empty() {
                        let parsed = crate::domain::message_content::compose_markdown_blocks(&text);
                        html.push_str(&render_compose_blocks_html(&parsed));
                        domain_blocks.extend(parsed);
                    } else {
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
                }
                OutgoingBlock::Code { language, code } => {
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
                    total_bytes = total_bytes.saturating_add(code.len());
                    if !plain.is_empty() {
                        plain.push('\n');
                    }
                    plain.push_str("Bloco de código");
                    html.push_str("<pre><code class=\"language-");
                    html.push_str(&escape_graph_html(&language));
                    html.push_str("\">");
                    html.push_str(&escape_graph_html(&code).replace('\n', "<br>"));
                    html.push_str("</code></pre>");
                    domain_blocks.push(MessageBlock::Code {
                        language: language.to_ascii_lowercase(),
                        code,
                    });
                }
                OutgoingBlock::Image { name, base64, .. } => {
                    use base64::Engine as _;
                    let bytes = BASE64.decode(base64.as_bytes()).map_err(|_| {
                        AppError::new(
                            "message_image_invalid",
                            "A imagem selecionada não pôde ser lida.",
                        )
                    })?;
                    if bytes.is_empty() || bytes.len() > MAX_MESSAGE_IMAGE_BYTES {
                        return Err(AppError::new(
                            "message_image_size",
                            "Cada imagem pode ter no máximo 8 MB.",
                        ));
                    }
                    let content_type = outgoing_image_content_type(&bytes).ok_or_else(|| {
                        AppError::new(
                            "message_image_type",
                            "Use uma imagem PNG, JPEG, GIF ou WebP.",
                        )
                    })?;
                    total_bytes = total_bytes.saturating_add(bytes.len());
                    let temporary_id = (hosted_contents.len() + 1).to_string();
                    html.push_str(&format!(
                        "<p><img src=\"../hostedContents/{temporary_id}/$value\" alt=\"{}\"></p>",
                        escape_graph_html(&name)
                    ));
                    hosted_contents.push(json!({
                        "@microsoft.graph.temporaryId": temporary_id,
                        "contentBytes": BASE64.encode(&bytes),
                        "contentType": content_type,
                    }));
                    if !plain.is_empty() {
                        plain.push('\n');
                    }
                    plain.push_str("Imagem");
                    domain_blocks.push(MessageBlock::Image {
                        source: ImageSource::Hosted { id: temporary_id },
                        alt: name,
                        width: None,
                        height: None,
                        inline_emoji: false,
                    });
                }
                OutgoingBlock::File { .. } => {
                    return Err(AppError::new(
                        "message_file_not_supported",
                        "O envio de arquivos ainda não está integrado ao Teams Chat Service.",
                    ));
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
                    total_bytes = total_bytes.saturating_add(
                        message_id.len() + sender_name.len() + time.len() + preview.len(),
                    );
                    if !plain.is_empty() {
                        plain.push('\n');
                    }
                    plain.push_str(&format!("{sender_name}: {preview}"));
                    html.push_str("<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"");
                    html.push_str(&escape_graph_html(&message_id));
                    html.push_str("\"><strong itemprop=\"mri\">");
                    html.push_str(&escape_graph_html(&sender_name));
                    html.push_str("</strong><span itemprop=\"time\">");
                    html.push_str(&escape_graph_html(&time));
                    html.push_str("</span><p itemprop=\"preview\">");
                    html.push_str(&escape_graph_html(&preview).replace('\n', "<br>"));
                    html.push_str("</p></blockquote>");
                    domain_blocks.push(MessageBlock::Quote {
                        message_id,
                        sender_name: Some(sender_name),
                        time: Some(time),
                        preview,
                        media: Vec::new(),
                    });
                }
            }
        }
        if plain.is_empty() || total_bytes > 8 * 1024 * 1024 {
            return Err(AppError::new(
                "message_content_invalid",
                "A mensagem está vazia ou excede o limite de 8 MB.",
            ));
        }
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "ChatMessage.Send")
            .await
            .map_err(auth_app_error)?;
        let url = format!(
            "{GRAPH_ROOT}/chats/{}/messages",
            urlencoding_segment(chat_id)
        );
        let mut payload = json!({
            "importance": if is_important { "high" } else { "normal" },
            "body": { "contentType": "html", "content": html }
        });
        if !graph_mentions.is_empty() {
            payload["mentions"] = Value::Array(graph_mentions.clone());
        }
        if !hosted_contents.is_empty() {
            payload["hostedContents"] = Value::Array(hosted_contents);
        }
        let response = self
            .http
            .post(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .json(&payload)
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "connection_lost",
                    "Não foi possível enviar a mensagem ao Teams.",
                )
            })?;
        let status = response.status();
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            let details = response.json::<Value>().await.ok();
            let code = details
                .as_ref()
                .and_then(|v| v.pointer("/error/code"))
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let message = details
                .as_ref()
                .and_then(|v| v.pointer("/error/message"))
                .and_then(Value::as_str)
                .unwrap_or("sem detalhes do Graph");
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else if status.as_u16() == 403 {
                    "graph_forbidden"
                } else {
                    "graph_request_failed"
                },
                format!(
                    "Microsoft Graph respondeu HTTP {} ({code}) ao enviar a mensagem: {message}",
                    status.as_u16()
                ),
            ));
        }
        let graph_message: GraphMessage = response.json().await.map_err(|_| {
            AppError::new(
                "graph_response_invalid",
                "A resposta do envio não pôde ser lida.",
            )
        })?;
        let mut message = graph_message.into_domain(chat_id, "");
        message.is_mine = true;
        message.delivery_state = "sent".into();
        message.is_important = is_important;
        if message.body.trim().is_empty() {
            message.body = plain;
        }
        if message.content.blocks.is_empty() {
            message.content.blocks = domain_blocks;
        }
        if message.content.mentions.is_empty() {
            message.content.mentions = graph_mentions;
        }
        Ok(message)
    }
}

fn first_named_giphy_url(value: &Value, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        value
            .get(*name)
            .and_then(Value::as_str)
            .and_then(first_giphy_url)
    })
}

fn first_giphy_url(value: &str) -> Option<String> {
    let value = value.replace("&amp;", "&");
    let candidate = if let Ok(url) = url::Url::parse(value.trim()) {
        url.to_string()
    } else {
        let start = value.find("https://")?;
        let tail = &value[start..];
        let end = tail
            .find(['\"', '\'', '<', '>', ' ', '\n', '\r'])
            .unwrap_or(tail.len());
        tail[..end].trim_end_matches([',', ')', ';']).to_owned()
    };
    let parsed = url::Url::parse(&candidate).ok()?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !parsed.host_str().is_some_and(|host| {
            host.eq_ignore_ascii_case("giphy.com")
                || host.to_ascii_lowercase().ends_with(".giphy.com")
        })
    {
        return None;
    }
    Some(parsed.to_string())
}

pub(super) fn escape_graph_html(text: &str) -> String {
    text.chars().fold(String::new(), |mut output, ch| {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(ch),
        }
        output
    })
}

fn render_compose_blocks_html(blocks: &[MessageBlock]) -> String {
    let mut output = String::new();
    let mut inline = String::new();
    let flush_inline = |output: &mut String, inline: &mut String| {
        if !inline.is_empty() {
            output.push_str("<p>");
            output.push_str(inline);
            output.push_str("</p>");
            inline.clear();
        }
    };
    for block in blocks {
        match block {
            MessageBlock::Text { text } => {
                inline.push_str(&escape_graph_html(text).replace('\n', "<br>"));
            }
            MessageBlock::StyledText { text, style } => {
                inline.push_str(&render_compose_styled_text(text, style));
            }
            MessageBlock::InlineCode { code } => {
                inline.push_str("<code>");
                inline.push_str(&escape_graph_html(code));
                inline.push_str("</code>");
            }
            MessageBlock::Link { text, url } => {
                if safe_compose_link(url) {
                    inline.push_str("<a href=\"");
                    inline.push_str(&escape_graph_html(url));
                    inline.push_str("\">");
                    inline.push_str(&escape_graph_html(text));
                    inline.push_str("</a>");
                } else {
                    inline.push_str(&escape_graph_html(text));
                }
            }
            MessageBlock::Mention { text, .. } => inline.push_str(&escape_graph_html(text)),
            MessageBlock::Code { language, code } => {
                flush_inline(&mut output, &mut inline);
                let language = language
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '-'))
                    .take(32)
                    .collect::<String>();
                output.push_str("<pre><code");
                if !language.is_empty() {
                    output.push_str(" class=\"language-");
                    output.push_str(&language);
                    output.push('"');
                }
                output.push('>');
                output.push_str(&escape_graph_html(code));
                output.push_str("</code></pre>");
            }
            MessageBlock::BlockQuote { blocks } => {
                flush_inline(&mut output, &mut inline);
                output.push_str("<blockquote>");
                output.push_str(&render_compose_blocks_html(blocks));
                output.push_str("</blockquote>");
            }
            MessageBlock::List {
                ordered,
                start,
                items,
                ..
            } => {
                flush_inline(&mut output, &mut inline);
                if *ordered {
                    output.push_str("<ol");
                    if let Some(start) = start.filter(|start| *start != 1) {
                        output.push_str(" start=\"");
                        output.push_str(&start.to_string());
                        output.push('"');
                    }
                    output.push('>');
                } else {
                    output.push_str("<ul>");
                }
                for item in items {
                    output.push_str("<li>");
                    output.push_str(&render_compose_blocks_html(&item.blocks));
                    output.push_str("</li>");
                }
                output.push_str(if *ordered { "</ol>" } else { "</ul>" });
            }
            MessageBlock::HorizontalRule => {
                flush_inline(&mut output, &mut inline);
                output.push_str("<hr>");
            }
            MessageBlock::Quote {
                message_id,
                sender_name,
                time,
                preview,
                ..
            } => {
                flush_inline(&mut output, &mut inline);
                output.push_str(
                    "<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"",
                );
                output.push_str(&escape_graph_html(message_id));
                output.push_str("\"><strong itemprop=\"mri\">");
                output.push_str(&escape_graph_html(sender_name.as_deref().unwrap_or("")));
                output.push_str("</strong><span itemprop=\"time\">");
                output.push_str(&escape_graph_html(time.as_deref().unwrap_or("")));
                output.push_str("</span><p itemprop=\"preview\">");
                output.push_str(&escape_graph_html(preview).replace('\n', "<br>"));
                output.push_str("</p></blockquote>");
            }
            MessageBlock::Image {
                source: ImageSource::Public { url },
                alt,
                ..
            } if safe_composer_gif_url(url) => {
                flush_inline(&mut output, &mut inline);
                output.push_str("<p><img src=\"");
                output.push_str(&escape_graph_html(url));
                output.push_str("\" alt=\"");
                output.push_str(&escape_graph_html(alt));
                output.push_str("\"></p>");
            }
            MessageBlock::Table { .. }
            | MessageBlock::Carousel { .. }
            | MessageBlock::Card { .. }
            | MessageBlock::Chart { .. }
            | MessageBlock::Image { .. } => {}
        }
    }
    flush_inline(&mut output, &mut inline);
    output
}

fn safe_composer_gif_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            let host = host.to_ascii_lowercase();
            host == "giphy.com" || host.ends_with(".giphy.com")
        })
}

fn render_compose_styled_text(
    text: &str,
    style: &crate::domain::message_content::MessageTextStyle,
) -> String {
    let mut output = String::new();
    let mut closing = Vec::new();
    for (enabled, open, close) in [
        (style.bold, "<strong>", "</strong>"),
        (style.italic, "<em>", "</em>"),
        (style.underline, "<u>", "</u>"),
        (style.strike, "<del>", "</del>"),
    ] {
        if enabled {
            output.push_str(open);
            closing.push(close);
        }
    }
    if let Some(baseline) = style.baseline.as_deref() {
        let (open, close) = match baseline {
            "superscript" => ("<sup>", "</sup>"),
            "subscript" => ("<sub>", "</sub>"),
            _ => ("", ""),
        };
        if !open.is_empty() {
            output.push_str(open);
            closing.push(close);
        }
    }
    if let Some(size) = style.font_size {
        output.push_str("<span style=\"font-size:");
        output.push_str(&size.clamp(9, 32).to_string());
        output.push_str("px\">");
        closing.push("</span>");
    }
    output.push_str(&escape_graph_html(text).replace('\n', "<br>"));
    for close in closing.into_iter().rev() {
        output.push_str(close);
    }
    output
}

fn safe_compose_link(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

pub(super) fn render_outgoing_mentions(
    text: &str,
    mut mentions: Vec<OutgoingMention>,
    members: &[ChatMember],
    graph_mentions: &mut Vec<Value>,
) -> Result<String, AppError> {
    if mentions.is_empty() {
        return Ok(escape_graph_html(text));
    }
    if mentions.len() > 50 {
        return Err(AppError::new(
            "message_mentions_limit",
            "Use até 50 menções em uma mensagem.",
        ));
    }
    mentions.sort_by_key(|mention| mention.start);
    let mut output = String::new();
    output.push_str("<p>");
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
        let user_id = member.user_id.as_deref().ok_or_else(|| {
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
        if &text[start..end] != format!("@{display_name}") {
            return Err(AppError::new(
                "message_mention_invalid",
                "O texto de uma menção foi alterado. Escolha a pessoa novamente.",
            ));
        }
        output.push_str(&render_compose_inline_html(
            &crate::domain::message_content::compose_inline_markup(&text[cursor..start]),
        ));
        let mention_id = graph_mentions.len();
        output.push_str(&format!(
            "@<at id=\"{mention_id}\">{}</at>",
            escape_graph_html(display_name)
        ));
        graph_mentions.push(json!({
            "id": mention_id,
            "mentionText": display_name,
            "mentioned": {"user": {
                "displayName": display_name,
                "id": user_id,
                "userIdentityType": "aadUser"
            }}
        }));
        cursor = end;
    }
    output.push_str(&render_compose_inline_html(
        &crate::domain::message_content::compose_inline_markup(&text[cursor..]),
    ));
    output.push_str("</p>");
    Ok(output)
}

fn render_compose_inline_html(blocks: &[MessageBlock]) -> String {
    let mut output = String::new();
    for block in blocks {
        match block {
            MessageBlock::Text { text } => {
                output.push_str(&escape_graph_html(text).replace('\n', "<br>"));
            }
            MessageBlock::StyledText { text, style } => {
                output.push_str(&render_compose_styled_text(text, style));
            }
            MessageBlock::InlineCode { code } => {
                output.push_str("<code>");
                output.push_str(&escape_graph_html(code));
                output.push_str("</code>");
            }
            MessageBlock::Link { text, url } if safe_compose_link(url) => {
                output.push_str("<a href=\"");
                output.push_str(&escape_graph_html(url));
                output.push_str("\">");
                output.push_str(&escape_graph_html(text));
                output.push_str("</a>");
            }
            MessageBlock::Link { text, .. } | MessageBlock::Mention { text, .. } => {
                output.push_str(&escape_graph_html(text));
            }
            _ => {}
        }
    }
    output
}

pub(super) fn utf16_offset_to_byte(text: &str, target: usize) -> Option<usize> {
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

pub(crate) fn outgoing_image_content_type(bytes: &[u8]) -> Option<&'static str> {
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

pub(super) fn plain_text(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut inside_tag = false;
    for character in value.chars() {
        match character {
            '<' => inside_tag = true,
            '>' => inside_tag = false,
            _ if !inside_tag => output.push(character),
            _ => {}
        }
    }
    output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}
