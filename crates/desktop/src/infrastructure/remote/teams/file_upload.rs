use super::*;

pub(super) async fn upload_file_chunks(
    _http: reqwest::Client,
    mut file: std::fs::File,
    total: u64,
    upload_url: String,
    progress: Option<Arc<dyn Fn(u64, u64) + Send + Sync + 'static>>,
    mut cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<Value, AppError> {
    let parsed = Url::parse(&upload_url).map_err(|_| {
        AppError::new(
            "chat_file_upload_url",
            "A URL de envio do arquivo é inválida.",
        )
    })?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(AppError::new(
            "chat_file_upload_url",
            "O Graph retornou uma URL de envio insegura.",
        ));
    }
    let upload_http = crate::infrastructure::remote::shared_upload_http_client();
    let (sender, mut receiver) = tokio::sync::mpsc::channel::<Result<(u64, Vec<u8>), AppError>>(1);
    let reader = tokio::task::spawn_blocking(move || {
        let mut offset = 0u64;
        while offset < total {
            let size = (total - offset).min(CHAT_FILE_CHUNK_BYTES as u64) as usize;
            let mut chunk = vec![0; size];
            if let Err(_) = file.read_exact(&mut chunk) {
                let _ = sender.blocking_send(Err(AppError::new(
                    "chat_file_read",
                    "Não foi possível ler o arquivo selecionado.",
                )));
                return;
            }
            if sender.blocking_send(Ok((offset, chunk))).is_err() {
                return;
            }
            offset += size as u64;
        }
    });
    let mut final_body = None;
    loop {
        let next = if let Some(cancel) = cancel.as_mut() {
            tokio::select! {
                next = receiver.recv() => next,
                _ = wait_for_upload_cancel(cancel) => {
                    return Err(AppError::new(
                        "chat_file_upload_cancelled",
                        "O envio do arquivo foi cancelado.",
                    ));
                }
            }
        } else {
            receiver.recv().await
        };
        let Some(next) = next else { break };
        let (offset, chunk) = next?;
        if cancel.as_ref().is_some_and(|cancel| *cancel.borrow()) {
            return Err(AppError::new(
                "chat_file_upload_cancelled",
                "O envio do arquivo foi cancelado.",
            ));
        }
        let end = offset + chunk.len() as u64 - 1;
        let sent = end + 1;
        let request = upload_http
            .put(&upload_url)
            .header(
                reqwest::header::CONTENT_RANGE,
                format!("bytes {offset}-{end}/{total}"),
            )
            .body(chunk)
            .send();
        let result = if let Some(cancel) = cancel.as_mut() {
            tokio::select! {
                result = request => result,
                _ = wait_for_upload_cancel(cancel) => {
                    return Err(AppError::new(
                        "chat_file_upload_cancelled",
                        "O envio do arquivo foi cancelado.",
                    ));
                }
            }
        } else {
            request.await
        };
        let response = result.map_err(|_| {
            AppError::new(
                "connection_lost",
                "O envio do arquivo ao Teams foi interrompido.",
            )
        })?;
        let status = response.status();
        if end + 1 == total {
            if !(status.as_u16() == 200 || status.as_u16() == 201) {
                return Err(AppError::new(
                    "chat_file_upload",
                    format!(
                        "O Graph não concluiu o envio do arquivo (HTTP {}).",
                        status.as_u16()
                    ),
                ));
            }
            final_body = Some(response.json::<Value>().await.map_err(|_| {
                AppError::new(
                    "chat_file_upload",
                    "O Graph não retornou os dados do arquivo enviado.",
                )
            })?);
        } else if status.as_u16() != 202 {
            return Err(AppError::new(
                "chat_file_upload",
                format!(
                    "O Graph não aceitou um bloco do arquivo (HTTP {}).",
                    status.as_u16()
                ),
            ));
        }
        if let Some(progress) = &progress {
            progress(sent, total);
        }
    }
    reader
        .await
        .map_err(|_| AppError::new("chat_file_read", "A leitura do arquivo foi interrompida."))?;
    final_body.ok_or_else(|| {
        AppError::new(
            "chat_file_upload",
            "O Graph não concluiu o envio do arquivo.",
        )
    })
}

async fn wait_for_upload_cancel(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

pub(super) async fn graph_http_error(response: reqwest::Response, action: &str) -> AppError {
    let status = response.status();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    let code = body
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let message = body
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("sem detalhes do Graph");
    AppError::new(
        if status.as_u16() == 401 {
            "auth_required"
        } else if status.as_u16() == 403 {
            "graph_forbidden"
        } else {
            "graph_request_failed"
        },
        format!(
            "Microsoft Graph respondeu HTTP {} ({code}) ao {action}: {message}",
            status.as_u16()
        ),
    )
}

pub(super) fn graph_drive_item_url(
    drive_id: &str,
    item_id: &str,
    suffix: &str,
) -> Result<String, AppError> {
    let mut url = Url::parse(GRAPH_ROOT)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    let mut segments = url
        .path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    segments.extend(["drives", drive_id, "items", item_id]);
    if !suffix.is_empty() {
        segments.push(suffix);
    }
    drop(segments);
    Ok(url.to_string())
}

pub(super) fn chat_file_upload_session_url(name: &str) -> Result<String, AppError> {
    let mut name_url = Url::parse("https://graph.microsoft.com/")
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    name_url
        .path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .push(name);
    let encoded_name = name_url.path().trim_start_matches('/');
    Ok(format!(
        "{GRAPH_ROOT}/me/drive/root:/{}/{encoded_name}:/createUploadSession",
        CHAT_FILES_FOLDER.replace(' ', "%20")
    ))
}

pub(super) fn validate_upload_url(value: &str) -> Result<String, AppError> {
    let url = Url::parse(value).map_err(|_| {
        AppError::new(
            "chat_file_upload_url",
            "A URL de envio do arquivo é inválida.",
        )
    })?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(AppError::new(
            "chat_file_upload_url",
            "O Graph retornou uma URL de envio insegura.",
        ));
    }
    Ok(url.to_string())
}

pub(super) fn etag_guid(value: &str) -> Option<String> {
    let start = value.find('{')? + 1;
    let end = value[start..].find('}')? + start;
    let guid = &value[start..end];
    (guid.len() == 36 && guid.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-'))
        .then(|| guid.to_owned())
}

pub(super) fn teams_file_properties(files: &[UploadedChatFile]) -> Value {
    Value::Array(files.iter().map(|file| {
        let extension = file.name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
        let site_url = sharepoint_site_url(&file.content_url);
        json!({"@type":"http://schema.skype.com/File","version":2,"id":file.attachment_id,"itemid":file.attachment_id,"baseUrl":site_url,"type":extension,"fileType":extension,"title":file.name,"fileName":file.name,"state":"active","objectUrl":file.content_url,"fileInfo":{"itemId":null,"fileUrl":file.content_url,"siteUrl":site_url,"serverRelativeUrl":"","shareUrl":null,"shareId":null},"fileChicletState":{"serviceName":"p2p","state":"active"},"permissionScope":"users"})
    }).collect())
}

pub(super) fn teams_file_attachments(files: &[UploadedChatFile]) -> Vec<Value> {
    files.iter().map(|file| json!({"id":file.attachment_id,"contentType":"reference","contentUrl":file.content_url,"name":file.name,"webUrl":file.web_url})).collect()
}

pub(super) fn sharepoint_site_url(value: &str) -> String {
    let Ok(url) = Url::parse(value) else {
        return String::new();
    };
    let path = url.path();
    ["/personal/", "/sites/"]
        .iter()
        .find_map(|segment| {
            let start = path.find(segment)? + segment.len();
            let end = path[start..].find('/')? + start + 1;
            Some(format!(
                "{}://{}{}",
                url.scheme(),
                url.host_str()?,
                &path[..end]
            ))
        })
        .unwrap_or_default()
}

impl StartupData {
    pub(super) async fn upload_chat_file(
        &self,
        path: &str,
        name: &str,
        progress: Option<Arc<dyn Fn(u64, u64) + Send + Sync + 'static>>,
        cancel: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> Result<UploadedChatFile, AppError> {
        let path = path.to_owned();
        let (file, total) = tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(path).map_err(|_| {
                AppError::new(
                    "chat_file_read",
                    "Não foi possível abrir o arquivo selecionado.",
                )
            })?;
            let total = file
                .metadata()
                .map_err(|_| {
                    AppError::new(
                        "chat_file_read",
                        "Não foi possível ler os dados do arquivo.",
                    )
                })?
                .len();
            if total == 0 || total > MAX_CHAT_FILE_BYTES {
                return Err(AppError::new(
                    "chat_file_size",
                    "O arquivo precisa ter conteúdo e não pode exceder 250 MB.",
                ));
            }
            Ok::<_, AppError>((file, total))
        })
        .await
        .map_err(|_| AppError::new("chat_file_read", "A leitura do arquivo foi interrompida."))??;
        let session_url = chat_file_upload_session_url(name)?;
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "Files.ReadWrite")
            .await
            .map_err(auth_app_error)?;
        let response = self
            .http
            .post(session_url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .json(&json!({"item":{"@microsoft.graph.conflictBehavior":"rename","name":name}}))
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "connection_lost",
                    "Não foi possível iniciar o envio do arquivo ao Teams.",
                )
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(graph_http_error(response, "iniciar o envio do arquivo").await);
        }
        let session: GraphUploadSession = response.json().await.map_err(|_| {
            AppError::new(
                "chat_file_upload",
                "O Graph não retornou uma sessão de envio válida.",
            )
        })?;
        let upload_url = validate_upload_url(&session.upload_url)?;
        let body = upload_file_chunks(self.http.clone(), file, total, upload_url, progress, cancel)
            .await?;
        let item: GraphUploadedItem = serde_json::from_value(body).map_err(|_| {
            AppError::new(
                "chat_file_upload",
                "O Graph não confirmou os dados do arquivo enviado.",
            )
        })?;
        let drive_id = item
            .parent_reference
            .and_then(|parent| parent.drive_id)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "chat_file_upload",
                    "O Graph não identificou a biblioteca do arquivo.",
                )
            })?;
        let attachment_id = item.e_tag.as_deref().and_then(etag_guid).ok_or_else(|| {
            AppError::new(
                "chat_file_upload",
                "O Graph não retornou a versão necessária para compartilhar o arquivo.",
            )
        })?;
        let web_url = item.web_url.ok_or_else(|| {
            AppError::new(
                "chat_file_upload",
                "O Graph não retornou o link do arquivo.",
            )
        })?;
        let content_url = item
            .web_dav_url
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| web_url.clone());
        Ok(UploadedChatFile {
            name: item.name,
            web_url,
            content_url,
            attachment_id,
            drive_id,
            item_id: item.id,
        })
    }

    pub(super) async fn share_chat_file(
        &self,
        file: &UploadedChatFile,
        user_ids: &[String],
    ) -> Result<(), AppError> {
        if user_ids.is_empty() {
            return Ok(());
        }
        let url = graph_drive_item_url(&file.drive_id, &file.item_id, "invite")?;
        let recipients = user_ids
            .iter()
            .map(|id| json!({"objectId":id}))
            .collect::<Vec<_>>();
        let body = json!({"recipients":recipients,"roles":["read"],"requireSignIn":true,"sendInvitation":false});
        let (status, value) = self
            .graph_json_request(reqwest::Method::POST, &url, "Files.ReadWrite", Some(body))
            .await?;
        if status.as_u16() == 207 {
            let all_recipients_confirmed = value
                .get("value")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    !items.is_empty()
                        && items
                            .iter()
                            .all(|item| item.get("error").map_or(true, Value::is_null))
                });
            if !all_recipients_confirmed {
                return Err(AppError::new(
                    "chat_file_share_partial",
                    "O Graph não confirmou o acesso ao arquivo para todos os participantes.",
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn delete_chat_file(&self, file: &UploadedChatFile) -> Result<(), AppError> {
        let url = graph_drive_item_url(&file.drive_id, &file.item_id, "")?;
        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "Files.ReadWrite")
            .await
            .map_err(auth_app_error)?;
        let response = self
            .http
            .delete(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "connection_lost",
                    "Não foi possível remover o arquivo temporário.",
                )
            })?;
        if response.status().is_success() || response.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(AppError::new(
                "chat_file_cleanup",
                "O Graph não removeu o arquivo temporário.",
            ))
        }
    }
}
