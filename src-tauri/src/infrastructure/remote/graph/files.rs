use std::{fs::File, io::Read};

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use session::{Method, Request, Scope};
use url::Url;

use super::{GRAPH_ROOT, GraphClient};
use crate::{domain::teams::ChannelFile, errors::AppError};

const FILES_SCOPE: &str = "Files.ReadWrite";
const CHAT_FILES_FOLDER: &str = "Microsoft Teams Chat Files";
const UPLOAD_CHUNK_BYTES: usize = 327_680 * 4;
const MAX_CHAT_FILE_BYTES: u64 = 250 * 1024 * 1024;

#[derive(Debug)]
pub(super) struct UploadedChatFile {
    pub name: String,
    pub web_url: String,
    pub content_url: String,
    pub attachment_id: String,
    pub drive_id: String,
    pub item_id: String,
}

pub(super) struct ChannelFileReference {
    pub file: ChannelFile,
    pub attachment_id: String,
    pub content_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadSession {
    upload_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadedItem {
    id: String,
    name: String,
    web_url: Option<String>,
    web_dav_url: Option<String>,
    e_tag: Option<String>,
    size: Option<u64>,
    last_modified_date_time: Option<String>,
    parent_reference: Option<ParentReference>,
    folder: Option<FolderFacet>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderFacet {
    child_count: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ParentReference {
    drive_id: Option<String>,
}

impl GraphClient {
    pub async fn create_channel_folder(
        &self,
        drive_id: &str,
        parent_folder_id: &str,
        requested_name: &str,
    ) -> Result<ChannelFile, AppError> {
        let folder_name = validate_file_name(requested_name)?;
        validate_graph_identifier(drive_id, "biblioteca")?;
        validate_graph_identifier(parent_folder_id, "pasta pai")?;

        let url = super::graph_url(&["drives", drive_id, "items", parent_folder_id, "children"])?;
        let request = Request::with_body(
            Method::Post,
            url,
            json!({
                "name": folder_name,
                "folder": {},
                "@microsoft.graph.conflictBehavior": "rename"
            }),
        );
        let response = self.request(request, FILES_SCOPE).await?;
        if response.status != 201 {
            return Err(AppError::new(
                "channel_folder_create",
                "O Graph não confirmou a criação da pasta.",
            ));
        }
        let item = serde_json::from_value::<UploadedItem>(response.body).map_err(|_| {
            AppError::new(
                "channel_folder_create",
                "O Graph criou a pasta, mas retornou dados incompletos.",
            )
        })?;
        let child_count = item.folder.as_ref().and_then(|folder| folder.child_count);
        Ok(ChannelFile {
            id: item.id,
            name: item.name,
            web_url: item
                .web_url
                .as_deref()
                .and_then(super::sharepoint_file_url)
                .map(|url| url.to_string()),
            size: 0,
            last_modified_at: item.last_modified_date_time,
            is_folder: true,
            child_count: Some(child_count.unwrap_or(0)),
            mime_type: None,
        })
    }

    pub async fn rename_channel_file(
        &self,
        drive_id: &str,
        item_id: &str,
        requested_name: &str,
    ) -> Result<ChannelFile, AppError> {
        let name = validate_file_name(requested_name)?;
        validate_graph_identifier(drive_id, "biblioteca")?;
        validate_graph_identifier(item_id, "item")?;

        let url = graph_drive_item_url(drive_id, item_id)?;
        let response = self
            .request(
                Request::with_body(Method::Patch, url, json!({ "name": name })),
                FILES_SCOPE,
            )
            .await?;
        if response.status != 200 {
            return Err(AppError::new(
                "channel_file_rename",
                "O Graph não confirmou a renomeação do item.",
            ));
        }
        let item = serde_json::from_value::<UploadedItem>(response.body).map_err(|_| {
            AppError::new(
                "channel_file_rename",
                "O Graph renomeou o item, mas retornou dados incompletos.",
            )
        })?;
        let child_count = item.folder.as_ref().and_then(|folder| folder.child_count);
        Ok(ChannelFile {
            id: item.id,
            name: item.name,
            web_url: item
                .web_url
                .as_deref()
                .and_then(super::sharepoint_file_url)
                .map(|url| url.to_string()),
            size: item.size.unwrap_or_default(),
            last_modified_at: item.last_modified_date_time,
            is_folder: item.folder.is_some(),
            child_count,
            mime_type: None,
        })
    }

    pub async fn delete_channel_file(&self, drive_id: &str, item_id: &str) -> Result<(), AppError> {
        validate_graph_identifier(drive_id, "biblioteca")?;
        validate_graph_identifier(item_id, "item")?;

        let response = self
            .request(
                Request::delete(graph_drive_item_url(drive_id, item_id)?),
                FILES_SCOPE,
            )
            .await?;
        if response.status != 204 {
            return Err(AppError::new(
                "channel_file_delete",
                "O Graph não confirmou a remoção do item.",
            ));
        }
        Ok(())
    }

    pub(super) async fn upload_chat_file(
        &self,
        path: &str,
        requested_name: &str,
    ) -> Result<UploadedChatFile, AppError> {
        let file_name = requested_name.trim();
        if file_name.is_empty() || file_name.len() > 255 || file_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "chat_file_name",
                "O nome do arquivo é inválido.",
            ));
        }

        let mut file = File::open(path).map_err(|_| {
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

        let url = chat_file_upload_session_url(file_name)?;
        let created: UploadSession = self
            .request_json(
                Request::with_body(
                    Method::Post,
                    url,
                    json!({"item":{"@microsoft.graph.conflictBehavior":"rename","name":file_name}}),
                ),
                FILES_SCOPE,
            )
            .await?;
        validate_upload_url(&created.upload_url)?;

        let body = self
            .upload_file_chunks(&mut file, total, &created.upload_url)
            .await?;
        let item = serde_json::from_value::<UploadedItem>(body).map_err(|_| {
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

    pub async fn upload_channel_file(
        &self,
        drive_id: &str,
        folder_id: &str,
        path: &str,
        requested_name: &str,
    ) -> Result<ChannelFile, AppError> {
        let file_name = validate_file_name(requested_name)?;
        validate_graph_identifier(drive_id, "biblioteca")?;
        validate_graph_identifier(folder_id, "pasta")?;

        let mut file = File::open(path).map_err(|_| {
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
                    "Não foi possível ler os dados do arquivo.",
                )
            })?
            .len();
        validate_upload_size(total)?;

        let url = channel_file_upload_session_url(drive_id, folder_id, file_name)?;
        let created: UploadSession = self
            .request_json(
                Request::with_body(
                    Method::Post,
                    url,
                    json!({
                        "item": {
                            "@microsoft.graph.conflictBehavior": "rename",
                            "name": file_name
                        }
                    }),
                ),
                FILES_SCOPE,
            )
            .await?;
        validate_upload_url(&created.upload_url)?;

        let body = self
            .upload_file_chunks(&mut file, total, &created.upload_url)
            .await?;
        let item = serde_json::from_value::<UploadedItem>(body).map_err(|_| {
            AppError::new(
                "channel_file_upload",
                "O Graph não confirmou os dados do arquivo enviado.",
            )
        })?;
        Ok(ChannelFile {
            id: item.id,
            name: item.name,
            web_url: item
                .web_url
                .as_deref()
                .and_then(super::sharepoint_file_url)
                .map(|url| url.to_string()),
            size: item.size.unwrap_or(total),
            last_modified_at: item.last_modified_date_time,
            is_folder: false,
            child_count: None,
            mime_type: None,
        })
    }

    pub(super) async fn upload_channel_file_reference(
        &self,
        drive_id: &str,
        folder_id: &str,
        path: &str,
        requested_name: &str,
    ) -> Result<ChannelFileReference, AppError> {
        let file = self
            .upload_channel_file(drive_id, folder_id, path, requested_name)
            .await?;
        let mut url = Url::parse(&graph_drive_item_url(drive_id, &file.id)?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.query_pairs_mut()
            .append_pair("$select", "id,name,eTag,webDavUrl");
        let item: UploadedItem = self.get_json(url.as_str(), FILES_SCOPE).await?;
        let attachment_id = item.e_tag.as_deref().and_then(etag_guid).ok_or_else(|| {
            AppError::new(
                "channel_file_attachment_metadata",
                "O arquivo foi enviado, mas o Graph não retornou um eTag válido para anexá-lo.",
            )
        })?;
        let content_url = item
            .web_dav_url
            .as_deref()
            .and_then(super::sharepoint_file_url)
            .map(|url| url.to_string())
            .ok_or_else(|| {
                AppError::new(
                    "channel_file_attachment_metadata",
                    "O arquivo foi enviado, mas o Graph não retornou um webDavUrl SharePoint válido.",
                )
            })?;
        Ok(ChannelFileReference {
            file,
            attachment_id,
            content_url,
        })
    }

    async fn upload_file_chunks(
        &self,
        file: &mut File,
        total: u64,
        upload_url: &str,
    ) -> Result<Value, AppError> {
        let mut offset = 0u64;
        let mut buffer = vec![0u8; UPLOAD_CHUNK_BYTES];
        while offset < total {
            let remaining = (total - offset) as usize;
            let chunk_len = remaining.min(buffer.len());
            file.read_exact(&mut buffer[..chunk_len]).map_err(|_| {
                AppError::new("chat_file_read", "A leitura do arquivo foi interrompida.")
            })?;
            let end = offset + chunk_len as u64 - 1;
            let request = Request::anonymous_bytes(
                Method::Put,
                upload_url.to_owned(),
                vec![(
                    "Content-Range".into(),
                    format!("bytes {offset}-{end}/{total}"),
                )],
                base64::engine::general_purpose::STANDARD.encode(&buffer[..chunk_len]),
            );
            let answer = self
                .auth
                .session()
                .await?
                .send(request, &Scope::graph(FILES_SCOPE))
                .await
                .map_err(|_| {
                    AppError::new(
                        "chat_file_upload",
                        "O Graph não conseguiu enviar um bloco do arquivo.",
                    )
                })?;
            if answer.status == 202 {
                offset = end + 1;
                continue;
            }
            if matches!(answer.status, 200 | 201) && end + 1 == total {
                return Ok(answer.body);
            }
            return Err(AppError::new(
                "chat_file_upload",
                "O Graph recusou o envio do arquivo.",
            ));
        }
        Err(AppError::new(
            "chat_file_upload",
            "O Graph não confirmou o envio do arquivo.",
        ))
    }

    pub(super) async fn share_chat_file(
        &self,
        file: &UploadedChatFile,
        user_ids: &[String],
    ) -> Result<(), AppError> {
        if user_ids.is_empty() {
            return Ok(());
        }
        let url = graph_item_invite_url(&file.drive_id, &file.item_id)?;
        let recipients: Vec<Value> = user_ids.iter().map(|id| json!({"objectId":id})).collect();
        let mut request = Request::with_body(
            Method::Post,
            url,
            json!({
                "recipients": recipients,
                "roles": ["read"],
                "requireSignIn": true,
                "sendInvitation": false
            }),
        );
        request
            .headers
            .push(("Content-Type".into(), "application/json".into()));
        let response = self.request(request, FILES_SCOPE).await?;
        if response.status == 207 {
            let all_recipients_confirmed = response
                .body
                .get("value")
                .and_then(Value::as_array)
                .map(|permissions| {
                    !permissions.is_empty()
                        && permissions
                            .iter()
                            .all(|permission| permission.get("error").map_or(true, Value::is_null))
                })
                .unwrap_or(false);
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
        let url = graph_drive_item_url(&file.drive_id, &file.item_id)?;
        self.request(Request::delete(url), FILES_SCOPE).await?;
        Ok(())
    }
}

fn validate_file_name(value: &str) -> Result<&str, AppError> {
    let value = value.trim();
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.chars().count() > 255
        || value.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        })
    {
        return Err(AppError::new(
            "channel_file_name",
            "O nome do arquivo é inválido.",
        ));
    }
    Ok(value)
}

fn validate_graph_identifier(value: &str, field: &str) -> Result<(), AppError> {
    if value.trim().is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            "channel_file_location",
            format!("O identificador da {field} é inválido."),
        ));
    }
    Ok(())
}

fn validate_upload_size(size: u64) -> Result<(), AppError> {
    if size == 0 || size > MAX_CHAT_FILE_BYTES {
        return Err(AppError::new(
            "channel_file_size",
            "O arquivo precisa ter conteúdo e não pode exceder 250 MB.",
        ));
    }
    Ok(())
}

fn channel_file_upload_session_url(
    drive_id: &str,
    folder_id: &str,
    file_name: &str,
) -> Result<String, AppError> {
    let encode_segment = |value: &str| -> Result<String, AppError> {
        let mut url = Url::parse("https://graph.microsoft.com/")
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.path_segments_mut()
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
            .push(value);
        Ok(url.path().trim_start_matches('/').to_owned())
    };
    let drive_id = encode_segment(drive_id)?;
    let folder_id = encode_segment(folder_id)?;
    let file_name = encode_segment(file_name)?;
    Ok(format!(
        "{GRAPH_ROOT}/drives/{drive_id}/items/{folder_id}:/{file_name}:/createUploadSession"
    ))
}

pub(super) fn teams_file_properties(files: &[UploadedChatFile]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|file| {
                let extension = file
                    .name
                    .rsplit_once('.')
                    .map(|(_, extension)| extension.to_ascii_lowercase())
                    .unwrap_or_default();
                let site_url = sharepoint_site_url(&file.content_url);
                json!({
                    "@type": "http://schema.skype.com/File",
                    "version": 2,
                    "id": file.attachment_id,
                    "itemid": file.attachment_id,
                    "baseUrl": site_url,
                    "type": extension,
                    "fileType": extension,
                    "title": file.name,
                    "fileName": file.name,
                    "state": "active",
                    "objectUrl": file.content_url,
                    "fileInfo": {
                        "itemId": null,
                        "fileUrl": file.content_url,
                        "siteUrl": site_url,
                        "serverRelativeUrl": "",
                        "shareUrl": null,
                        "shareId": null
                    },
                    "fileChicletState": {"serviceName": "p2p", "state": "active"},
                    "permissionScope": "users"
                })
            })
            .collect(),
    )
}

pub(super) fn teams_file_attachments(files: &[UploadedChatFile]) -> Vec<Value> {
    files
        .iter()
        .map(|file| {
            json!({
                "id": file.attachment_id,
                "contentType": "reference",
                "contentUrl": file.content_url,
                "name": file.name,
                "webUrl": file.web_url
            })
        })
        .collect()
}

fn sharepoint_site_url(value: &str) -> String {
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

fn chat_file_upload_session_url(file_name: &str) -> Result<String, AppError> {
    let mut name_url = Url::parse("https://graph.microsoft.com/")
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    name_url
        .path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .push(file_name);
    let encoded_name = name_url.path().trim_start_matches('/');
    Ok(format!(
        "{GRAPH_ROOT}/me/drive/root:/{}/{encoded_name}:/createUploadSession",
        CHAT_FILES_FOLDER.replace(' ', "%20")
    ))
}

fn graph_item_invite_url(drive_id: &str, item_id: &str) -> Result<String, AppError> {
    Ok(format!(
        "{}/invite",
        graph_drive_item_url(drive_id, item_id)?
    ))
}

fn graph_drive_item_url(drive_id: &str, item_id: &str) -> Result<String, AppError> {
    let mut url = Url::parse(&format!("{GRAPH_ROOT}/drives/"))
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    url.path_segments_mut()
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
        .extend([drive_id, "items", item_id]);
    Ok(url.to_string())
}

fn validate_upload_url(value: &str) -> Result<(), AppError> {
    let url = Url::parse(value).map_err(|_| {
        AppError::new(
            "chat_file_upload",
            "O Graph retornou um endereço de upload inválido.",
        )
    })?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || url.username() != ""
        || url.password().is_some()
    {
        return Err(AppError::new(
            "chat_file_upload",
            "O Graph retornou um endereço de upload inseguro.",
        ));
    }
    Ok(())
}

fn etag_guid(etag: &str) -> Option<String> {
    let start = etag.find('{')? + 1;
    let length = etag[start..].find('}')?;
    let id = &etag[start..start + length];
    (!id.is_empty()).then(|| id.to_owned())
}
