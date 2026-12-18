use super::*;
use crate::{
    domain::teams::{ChannelFile, ChannelFilesPage},
    startup_trace::TraceHttpRequest as _,
};

const CHANNEL_FILES_SCOPE: &str = "Files.ReadWrite.All";
const CHANNEL_FILES_MAX_PAGES: usize = 200;

impl StartupData {
    /// Loads files from the SharePoint drive attached to a Teams channel.
    /// `folder_id` is an item id in that drive; `None` selects the channel root.
    pub async fn channel_files_page(
        &self,
        team_id: &str,
        channel_id: &str,
        folder_id: Option<&str>,
    ) -> Result<ChannelFilesPage, AppError> {
        validate_graph_identifier(team_id)?;
        validate_graph_identifier(channel_id)?;
        if let Some(folder_id) = folder_id {
            validate_graph_identifier(folder_id)?;
        }
        let token = self.channel_files_token().await?;
        let folder_url = channel_files_folder_url(team_id, channel_id)?;
        let response = self
            .http
            .get(folder_url)
            .bearer_auth(&token)
            .header("Accept", "application/json")
            .send_traced()
            .await
            .map_err(|_| graph_connection_error("carregar a pasta do canal"))?;
        if !response.status().is_success() {
            return Err(super::file_upload::graph_http_error(
                response,
                "carregar a pasta do canal",
            )
            .await);
        }
        let root: Value = response.json().await.map_err(|_| {
            AppError::new(
                "channel_files_invalid",
                "O Graph retornou uma pasta de arquivos inválida.",
            )
        })?;
        let drive_id = root
            .pointer("/parentReference/driveId")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "channel_files_drive_missing",
                    "O Graph não informou a biblioteca de arquivos deste canal.",
                )
            })?
            .to_owned();
        let root_id = root
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "channel_files_folder_missing",
                    "O Graph não informou a pasta deste canal.",
                )
            })?
            .to_owned();
        let current_id = folder_id.unwrap_or(&root_id).to_owned();
        let mut request_url = channel_files_children_url(&drive_id, &current_id)?;
        let mut items = Vec::new();
        for page in 0..CHANNEL_FILES_MAX_PAGES {
            let response = self
                .http
                .get(&request_url)
                .bearer_auth(&token)
                .header("Accept", "application/json")
                .send_traced()
                .await
                .map_err(|_| graph_connection_error("listar arquivos do canal"))?;
            if !response.status().is_success() {
                return Err(super::file_upload::graph_http_error(
                    response,
                    "listar arquivos do canal",
                )
                .await);
            }
            let body: Value = response.json().await.map_err(|_| {
                AppError::new(
                    "channel_files_invalid",
                    "A lista de arquivos do canal não pôde ser lida.",
                )
            })?;
            items.extend(
                body.get("value")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(parse_channel_file),
            );
            let Some(next) = body.get("@odata.nextLink").and_then(Value::as_str) else {
                break;
            };
            if page + 1 == CHANNEL_FILES_MAX_PAGES {
                return Err(AppError::new(
                    "channel_files_page_limit",
                    "Esta pasta tem mais páginas do que o limite de leitura atual.",
                ));
            }
            request_url = validate_graph_next_link(next)?;
        }
        items.sort_by(|left, right| {
            right
                .is_folder
                .cmp(&left.is_folder)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        let notification_settings = self
            .channel_notifications(&[channel_id.to_owned()])
            .await
            .ok()
            .and_then(|settings| settings.get(channel_id).cloned());
        Ok(ChannelFilesPage {
            drive_id,
            folder_id: current_id,
            folder_name: root
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Arquivos do canal")
                .to_owned(),
            items,
            next_cursor: None,
            notification_settings,
        })
    }

    pub async fn create_channel_file_folder(
        &self,
        drive_id: &str,
        parent_folder_id: &str,
        name: &str,
    ) -> Result<ChannelFile, AppError> {
        validate_graph_identifier(drive_id)?;
        validate_graph_identifier(parent_folder_id)?;
        let name = validate_sharepoint_name(name)?;
        let url = channel_files_children_url(drive_id, parent_folder_id)?;
        let body = json!({
            "name": name,
            "folder": {},
            "@microsoft.graph.conflictBehavior": "rename"
        });
        let value = self
            .channel_files_graph_json(reqwest::Method::POST, &url, Some(body))
            .await?;
        parse_channel_file(&value).ok_or_else(|| {
            AppError::new(
                "channel_files_invalid",
                "O Graph criou a pasta, mas não retornou os dados dela.",
            )
        })
    }

    pub async fn rename_channel_file(
        &self,
        drive_id: &str,
        item_id: &str,
        name: &str,
    ) -> Result<(), AppError> {
        validate_graph_identifier(drive_id)?;
        validate_graph_identifier(item_id)?;
        let name = validate_sharepoint_name(name)?;
        let url = super::file_upload::graph_drive_item_url(drive_id, item_id, "")?;
        self.channel_files_graph_json(reqwest::Method::PATCH, &url, Some(json!({ "name": name })))
            .await?;
        Ok(())
    }

    pub async fn delete_channel_file(&self, drive_id: &str, item_id: &str) -> Result<(), AppError> {
        validate_graph_identifier(drive_id)?;
        validate_graph_identifier(item_id)?;
        let token = self.channel_files_token().await?;
        let url = super::file_upload::graph_drive_item_url(drive_id, item_id, "")?;
        let response = self
            .http
            .delete(url)
            .bearer_auth(token)
            .send_traced()
            .await
            .map_err(|_| graph_connection_error("remover o arquivo do canal"))?;
        if response.status().is_success() || response.status().as_u16() == 404 {
            Ok(())
        } else {
            Err(super::file_upload::graph_http_error(response, "remover o arquivo do canal").await)
        }
    }

    pub async fn upload_channel_file(
        &self,
        drive_id: &str,
        parent_folder_id: &str,
        path: PathBuf,
    ) -> Result<ChannelFile, AppError> {
        validate_graph_identifier(drive_id)?;
        validate_graph_identifier(parent_folder_id)?;
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| {
                AppError::new(
                    "channel_file_name",
                    "O nome do arquivo selecionado não é válido.",
                )
            })?;
        let name = validate_sharepoint_name(name)?;
        let (file, total) = tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(path).map_err(|_| {
                AppError::new(
                    "channel_file_read",
                    "Não foi possível abrir o arquivo selecionado.",
                )
            })?;
            let total = file
                .metadata()
                .map_err(|_| {
                    AppError::new(
                        "channel_file_read",
                        "Não foi possível ler os dados do arquivo selecionado.",
                    )
                })?
                .len();
            if total == 0 || total > MAX_CHAT_FILE_BYTES {
                return Err(AppError::new(
                    "channel_file_size",
                    "O arquivo precisa ter conteúdo e não pode exceder 250 MB.",
                ));
            }
            Ok::<_, AppError>((file, total))
        })
        .await
        .map_err(|_| {
            AppError::new(
                "channel_file_read",
                "A leitura do arquivo foi interrompida.",
            )
        })??;

        let session_url = channel_file_upload_session_url(drive_id, parent_folder_id, &name)?;
        let body = self
            .channel_files_graph_json(
                reqwest::Method::POST,
                &session_url,
                Some(json!({
                    "item": {
                        "@microsoft.graph.conflictBehavior": "rename",
                        "name": name
                    }
                })),
            )
            .await?;
        let upload_url = body
            .get("uploadUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                AppError::new(
                    "channel_file_upload",
                    "O Graph não retornou a sessão de envio do arquivo.",
                )
            })?;
        let upload_url = super::file_upload::validate_upload_url(upload_url)?;
        let uploaded = super::file_upload::upload_file_chunks(
            self.http.clone(),
            file,
            total,
            upload_url,
            None,
            None,
        )
        .await?;
        parse_channel_file(&uploaded).ok_or_else(|| {
            AppError::new(
                "channel_file_upload",
                "O Graph concluiu o envio, mas não retornou os dados do arquivo.",
            )
        })
    }

    async fn channel_files_token(&self) -> Result<String, AppError> {
        self.auth
            .access_token("https://graph.microsoft.com", CHANNEL_FILES_SCOPE)
            .await
            .map_err(auth_app_error)
    }

    async fn channel_files_graph_json(
        &self,
        method: reqwest::Method,
        url: &str,
        body: Option<Value>,
    ) -> Result<Value, AppError> {
        let token = self.channel_files_token().await?;
        let mut request = self
            .http
            .request(method, url)
            .bearer_auth(token)
            .header("Accept", "application/json");
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send_traced()
            .await
            .map_err(|_| graph_connection_error("alterar arquivos do canal"))?;
        if !response.status().is_success() {
            return Err(super::file_upload::graph_http_error(
                response,
                "alterar arquivos do canal",
            )
            .await);
        }
        Ok(response.json().await.unwrap_or(Value::Null))
    }
}

fn channel_files_folder_url(team_id: &str, channel_id: &str) -> Result<String, AppError> {
    let mut url = Url::parse(GRAPH_ROOT)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .extend(["teams", team_id, "channels", channel_id, "filesFolder"]);
    Ok(url.to_string())
}

fn channel_files_children_url(drive_id: &str, folder_id: &str) -> Result<String, AppError> {
    let mut url = Url::parse(&super::file_upload::graph_drive_item_url(
        drive_id, folder_id, "children",
    )?)
    .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.query_pairs_mut().append_pair(
        "$select",
        "id,name,webUrl,size,lastModifiedDateTime,folder,file,parentReference",
    );
    Ok(url.to_string())
}

fn channel_file_upload_session_url(
    drive_id: &str,
    folder_id: &str,
    name: &str,
) -> Result<String, AppError> {
    let mut encoded_name = Url::parse("https://graph.microsoft.com/")
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    encoded_name
        .path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .push(name);
    let encoded_name = encoded_name.path().trim_start_matches('/');
    let folder = super::file_upload::graph_drive_item_url(drive_id, folder_id, "")?;
    Ok(format!("{folder}:/{encoded_name}:/createUploadSession"))
}

pub(super) fn validate_graph_identifier(value: &str) -> Result<(), AppError> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "channel_files_invalid_id",
            "O identificador da biblioteca de arquivos é inválido.",
        ));
    }
    Ok(())
}

fn validate_sharepoint_name(value: &str) -> Result<String, AppError> {
    let name = value.trim();
    if name.is_empty()
        || name.len() > 255
        || name.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        })
        || name.ends_with('.')
    {
        return Err(AppError::new(
            "channel_file_name",
            "Use um nome de arquivo ou pasta válido.",
        ));
    }
    Ok(name.to_owned())
}

fn validate_graph_next_link(value: &str) -> Result<String, AppError> {
    let url = Url::parse(value).map_err(|_| {
        AppError::new(
            "channel_files_next_link",
            "O Graph retornou um endereço de paginação inválido.",
        )
    })?;
    if url.scheme() != "https"
        || url.host_str() != Some("graph.microsoft.com")
        || url.port().is_some()
        || !url.path().starts_with("/v1.0/")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(AppError::new(
            "channel_files_next_link",
            "O Graph retornou um endereço de paginação inseguro.",
        ));
    }
    Ok(url.to_string())
}

fn parse_channel_file(value: &Value) -> Option<ChannelFile> {
    Some(ChannelFile {
        id: value.get("id")?.as_str()?.to_owned(),
        name: value.get("name")?.as_str()?.to_owned(),
        web_url: value
            .get("webUrl")
            .and_then(Value::as_str)
            .map(str::to_owned),
        size: value
            .get("size")
            .and_then(Value::as_u64)
            .unwrap_or_default(),
        last_modified_at: value
            .get("lastModifiedDateTime")
            .and_then(Value::as_str)
            .map(str::to_owned),
        is_folder: value.get("folder").is_some_and(Value::is_object),
        child_count: value.pointer("/folder/childCount").and_then(Value::as_u64),
        mime_type: value
            .pointer("/file/mimeType")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn graph_connection_error(action: &str) -> AppError {
    AppError::new(
        "connection_lost",
        format!("Não foi possível conectar ao Microsoft Graph para {action}."),
    )
}
