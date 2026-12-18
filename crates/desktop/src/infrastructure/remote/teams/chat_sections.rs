use super::*;
use crate::startup_trace::TraceHttpRequest as _;

impl StartupData {
    /// Reads the same account-level section snapshot used by the Tauri chat list.
    /// This is the Teams CSA folders contract documented in the source adapter.
    pub async fn chat_sections(&self) -> Result<Vec<ChatSection>, AppError> {
        let snapshot = self.chat_sections_snapshot().await?;
        project_chat_sections(&snapshot)
    }

    pub async fn change_chat_sections(
        &self,
        mut change: SectionChange,
    ) -> Result<Vec<ChatSection>, AppError> {
        validate_chat_section_change(&mut change)?;
        let token = self
            .auth
            .access_token(CHAT_SECTIONS_RESOURCE, CHAT_SECTIONS_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let mut snapshot = self.chat_sections_snapshot_with_token(&token).await?;
        for attempt in 0..2 {
            let Some(write) = plan_chat_section_change(&snapshot, &change)? else {
                return project_chat_sections(&snapshot);
            };
            let response = self
                .http
                .request(write.method, &write.url)
                .bearer_auth(&token)
                .json(&write.body)
                .send_traced()
                .await
                .map_err(|_| {
                    AppError::new(
                        "teams_sections_unavailable",
                        "Não foi possível salvar as seções do Teams.",
                    )
                })?;
            let status = response.status();
            let body = response.json::<Value>().await.unwrap_or(Value::Null);
            if status.is_success() {
                // Action responses can be partial. Always reread the server's
                // canonical snapshot, matching the React adapter's behavior.
                snapshot = self.chat_sections_snapshot_with_token(&token).await?;
                return project_chat_sections(&snapshot);
            }
            if status == reqwest::StatusCode::PRECONDITION_FAILED && attempt == 0 {
                snapshot = self.chat_sections_snapshot_with_token(&token).await?;
                continue;
            }
            if status == reqwest::StatusCode::BAD_REQUEST
                && section_api_error_code(&body).is_some_and(|code| {
                    matches!(code, "ConversationAlreadyLinkedWithFolder" | "ItemNotFound")
                })
            {
                snapshot = self.chat_sections_snapshot_with_token(&token).await?;
                return project_chat_sections(&snapshot);
            }
            return Err(section_mutation_error(status));
        }
        Err(AppError::new(
            "teams_sections_conflict",
            "As seções mudaram no Teams. Atualize a lista e tente novamente.",
        ))
    }

    pub(super) async fn chat_sections_snapshot(&self) -> Result<Value, AppError> {
        let token = self
            .auth
            .access_token(CHAT_SECTIONS_RESOURCE, CHAT_SECTIONS_SCOPE)
            .await
            .map_err(auth_app_error)?;
        self.chat_sections_snapshot_with_token(&token).await
    }

    pub(super) async fn chat_sections_snapshot_with_token(
        &self,
        token: &str,
    ) -> Result<Value, AppError> {
        let response = self
            .http
            .get(CHAT_SECTIONS_URL)
            .bearer_auth(token)
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "teams_sections_unavailable",
                    "Não foi possível carregar as seções do Teams.",
                )
            })?;
        if !response.status().is_success() {
            return Err(AppError::new(
                if response.status().as_u16() == 403 {
                    "teams_sections_forbidden"
                } else {
                    "teams_sections_unavailable"
                },
                format!(
                    "O Teams respondeu HTTP {} ao carregar as seções.",
                    response.status().as_u16()
                ),
            ));
        }
        let snapshot: Value = response.json().await.map_err(|_| {
            AppError::new(
                "teams_sections_invalid",
                "A resposta de seções do Teams não pôde ser lida.",
            )
        })?;
        Ok(snapshot)
    }
}

pub(super) fn validate_chat_section_change(change: &mut SectionChange) -> Result<(), AppError> {
    let validate_id = |id: &str| {
        if id.trim().is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
            Err(AppError::new(
                "teams_sections_invalid",
                "A solicitação de alteração da seção é inválida.",
            ))
        } else {
            Ok(())
        }
    };
    let validate_name = |name: &mut String| {
        *name = name.trim().to_owned();
        if name.is_empty() || name.chars().count() > 50 || name.chars().any(char::is_control) {
            Err(AppError::new(
                "section_name_invalid",
                "Informe um nome de até 50 caracteres.",
            ))
        } else {
            Ok(())
        }
    };

    match change {
        SectionChange::Create { name } => validate_name(name),
        SectionChange::Rename { section_id, name } => {
            validate_id(section_id)?;
            validate_name(name)
        }
        SectionChange::Delete { section_id } => validate_id(section_id),
        SectionChange::MoveSection {
            section_id,
            target_id,
        } => {
            validate_id(section_id)?;
            validate_id(target_id)
        }
        SectionChange::MoveChat {
            chat_id,
            section_id,
            anchor,
        } => {
            validate_id(chat_id)?;
            if let Some(section_id) = section_id {
                validate_id(section_id)?;
            }
            if let Some(anchor) = anchor {
                validate_id(&anchor.chat_id)?;
            }
            Ok(())
        }
        SectionChange::SetExpanded { section_id, .. } => validate_id(section_id),
    }
}

pub(super) fn plan_chat_section_change(
    snapshot: &Value,
    change: &SectionChange,
) -> Result<Option<PlannedSectionWrite>, AppError> {
    let state = parse_remote_section_snapshot(snapshot)?;
    let folder_path = |id: &str| {
        let base = CHAT_SECTIONS_URL
            .split('?')
            .next()
            .unwrap_or(CHAT_SECTIONS_URL);
        format!(
            "{base}/{}?supportsAdditionalSystemGeneratedFolders=true&supportsSliceItems=true",
            urlencoding_segment(id)
        )
    };
    let collection_url = CHAT_SECTIONS_URL.to_owned();
    let base_body = |version: i64, fields: Value| {
        let mut body = json!({
            "folderHierarchyVersion": version,
            "supportsAdditionalSystemGeneratedFolders": true,
            "supportsSliceItems": true,
        });
        if let (Some(target), Some(fields)) = (body.as_object_mut(), fields.as_object()) {
            target.extend(fields.clone());
        }
        body
    };
    let action_write = |actions: Vec<Value>| PlannedSectionWrite {
        method: reqwest::Method::POST,
        url: collection_url.clone(),
        body: base_body(state.hierarchy_version, json!({ "actions": actions })),
    };
    let folder = |id: &str| state.folders.iter().find(|folder| folder.id == id);

    match change {
        SectionChange::Create { name } => Ok(Some(PlannedSectionWrite {
            method: reqwest::Method::POST,
            url: collection_url,
            body: base_body(
                state.hierarchy_version,
                json!({ "folderName": name, "actions": [{ "action": "AddFolder" }] }),
            ),
        })),
        SectionChange::Rename { section_id, name } => {
            let Some(section) = folder(section_id) else {
                return Err(section_conflict_error());
            };
            if section.kind != RemoteSectionKind::UserCreated {
                return Err(AppError::new(
                    "teams_sections_system",
                    "Essa seção padrão não pode ser excluída ou renomeada.",
                ));
            }
            if section.name == *name {
                return Ok(None);
            }
            Ok(Some(PlannedSectionWrite {
                method: reqwest::Method::PUT,
                url: folder_path(section_id),
                body: base_body(state.hierarchy_version, json!({ "folderName": name })),
            }))
        }
        SectionChange::Delete { section_id } => {
            let Some(section) = folder(section_id) else {
                return Ok(None);
            };
            if section.kind != RemoteSectionKind::UserCreated {
                return Err(AppError::new(
                    "teams_sections_system",
                    "Essa seção padrão não pode ser excluída ou renomeada.",
                ));
            }
            Ok(Some(PlannedSectionWrite {
                method: reqwest::Method::DELETE,
                url: folder_path(section_id),
                body: base_body(state.hierarchy_version, json!({})),
            }))
        }
        SectionChange::MoveSection {
            section_id,
            target_id,
        } => {
            let Some(source) = state.order.iter().position(|id| id == section_id) else {
                return Err(section_conflict_error());
            };
            let Some(target) = state.order.iter().position(|id| id == target_id) else {
                return Err(section_conflict_error());
            };
            if source == target {
                return Ok(None);
            }
            let mut order = state.order.clone();
            let moved = order.remove(source);
            order.insert(target, moved);
            Ok(Some(action_write(vec![json!({
                "action": "ReorderFolders",
                "newFoldersOrder": order,
            })])))
        }
        SectionChange::MoveChat {
            chat_id,
            section_id,
            anchor,
        } => {
            let current = state.folders.iter().find(|section| {
                section.kind != RemoteSectionKind::Other
                    && section.chat_ids.iter().any(|id| id == chat_id)
            });
            let Some(target_id) = section_id.as_deref() else {
                return Ok(current.map(|section| {
                    action_write(vec![json!({
                        "action": "RemoveItem",
                        "folderId": section.id,
                        "itemId": chat_id,
                    })])
                }));
            };
            let Some(target) = folder(target_id) else {
                return Err(section_conflict_error());
            };
            if target.kind == RemoteSectionKind::Other {
                return Err(AppError::new(
                    "teams_sections_system",
                    "Essa seção padrão não aceita conversas movidas.",
                ));
            }
            let others = target
                .chat_ids
                .iter()
                .filter(|id| id.as_str() != chat_id)
                .cloned()
                .collect::<Vec<_>>();
            let index = if let Some(anchor) = anchor {
                let Some(index) = others.iter().position(|id| id == &anchor.chat_id) else {
                    return Err(section_conflict_error());
                };
                index + usize::from(anchor.after)
            } else {
                others.len()
            };
            if target.chat_ids.iter().any(|id| id == chat_id) {
                let mut reordered = others;
                let insert_at = index.min(reordered.len());
                reordered.insert(insert_at, chat_id.clone());
                if reordered == target.chat_ids {
                    return Ok(None);
                }
                return Ok(Some(action_write(vec![json!({
                    "action": "ReorderItems",
                    "folderId": target_id,
                    "newItemsOrder": reordered,
                })])));
            }
            let mut actions = vec![json!({
                "action": "AddItem",
                "folderId": target_id,
                "itemId": chat_id,
                "itemIndex": index,
            })];
            if let Some(current) = current {
                actions.push(json!({
                    "action": "RemoveItem",
                    "folderId": current.id,
                    "itemId": chat_id,
                }));
            }
            Ok(Some(action_write(actions)))
        }
        SectionChange::SetExpanded {
            section_id,
            expanded,
        } => {
            let Some(section) = folder(section_id) else {
                return Err(section_conflict_error());
            };
            if section.expanded == *expanded {
                return Ok(None);
            }
            Ok(Some(PlannedSectionWrite {
                method: reqwest::Method::PUT,
                url: folder_path(section_id),
                body: base_body(state.hierarchy_version, json!({ "isExpanded": expanded })),
            }))
        }
    }
}

pub(super) fn parse_remote_section_snapshot(
    snapshot: &Value,
) -> Result<RemoteSectionSnapshot, AppError> {
    let version = snapshot
        .get("folderHierarchyVersion")
        .and_then(|value| match value {
            Value::Number(number) => number.as_i64().or_else(|| {
                number
                    .as_f64()
                    .filter(|value| value.is_finite() && value.fract() == 0.0)
                    .map(|value| value as i64)
            }),
            Value::String(value) => value.trim().parse::<i64>().ok(),
            _ => None,
        })
        .ok_or_else(section_snapshot_error)?;
    let raw_folders = snapshot
        .get("conversationFolders")
        .and_then(Value::as_array)
        .ok_or_else(section_snapshot_error)?;
    let folders = raw_folders
        .iter()
        .filter(|folder| folder.get("isDeleted").and_then(Value::as_bool) != Some(true))
        .filter_map(|folder| {
            let id = folder.get("id")?.as_str()?.to_owned();
            let kind = match folder.get("folderType")?.as_str()? {
                "Favorites" => RemoteSectionKind::Favorites,
                "UserCreated" => RemoteSectionKind::UserCreated,
                _ => RemoteSectionKind::Other,
            };
            let chat_ids = folder
                .get("conversationFolderItems")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|item| item.get("conversationId").and_then(Value::as_str))
                .map(str::to_owned)
                .collect();
            Some(RemoteSection {
                id,
                name: folder
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                kind,
                expanded: folder
                    .get("isExpanded")
                    .or_else(|| folder.get("expanded"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                chat_ids,
            })
        })
        .collect::<Vec<_>>();
    let parsed_ids = folders
        .iter()
        .map(|folder| folder.id.clone())
        .collect::<Vec<_>>();
    let order = snapshot
        .get("conversationFolderOrder")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|order| !order.is_empty())
        .unwrap_or(parsed_ids);
    Ok(RemoteSectionSnapshot {
        hierarchy_version: version,
        order,
        folders,
    })
}

pub(super) fn section_api_error_code(body: &Value) -> Option<&str> {
    body.pointer("/error/errorCode")
        .or_else(|| body.pointer("/error/code"))
        .and_then(Value::as_str)
}

pub(super) fn section_conflict_error() -> AppError {
    AppError::new(
        "teams_sections_conflict",
        "As seções mudaram no Teams. Atualize a lista e tente novamente.",
    )
}

pub(super) fn section_snapshot_error() -> AppError {
    AppError::new(
        "teams_sections_invalid",
        "A resposta de seções do Teams está incompleta.",
    )
}

pub(super) fn section_mutation_error(status: reqwest::StatusCode) -> AppError {
    if status == reqwest::StatusCode::FORBIDDEN {
        AppError::new(
            "teams_sections_forbidden",
            "O Teams não permitiu acessar ou alterar as seções desta conta.",
        )
    } else if status == reqwest::StatusCode::PRECONDITION_FAILED {
        section_conflict_error()
    } else {
        AppError::new(
            "teams_sections_unavailable",
            "Não foi possível sincronizar as seções do Teams.",
        )
    }
}

pub(super) fn project_chat_sections(snapshot: &Value) -> Result<Vec<ChatSection>, AppError> {
    let folders = snapshot
        .get("conversationFolders")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::new(
                "teams_sections_invalid",
                "A resposta de seções do Teams está incompleta.",
            )
        })?;
    let order = snapshot
        .get("conversationFolderOrder")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .enumerate()
                .map(|(index, id)| (id.to_owned(), index))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let mut raw = folders
        .iter()
        .filter_map(|folder| {
            if folder.get("isDeleted").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let id = folder
                .get("id")
                .or_else(|| folder.get("folderId"))?
                .as_str()?
                .to_owned();
            let kind = folder
                .get("kind")
                .or_else(|| folder.get("folderType"))
                .or_else(|| folder.get("type"))?
                .as_str()?
                .to_ascii_lowercase();
            let (kind, title) = match kind.as_str() {
                "favorites" => (SectionKind::Favorites, "Favoritos".to_owned()),
                "mutedchats" => (SectionKind::MutedChats, "Silenciados".to_owned()),
                "meetingchats" => (SectionKind::MeetingChats, "Reuniões".to_owned()),
                "recent" | "recentchats" | "conversations" => {
                    (SectionKind::Conversations, "Conversas".to_owned())
                }
                "usercreated" | "custom" => (
                    SectionKind::Custom,
                    folder
                        .get("name")
                        .or_else(|| folder.get("folderName"))?
                        .as_str()?
                        .to_owned(),
                ),
                _ => return None,
            };
            // The CSA contract used by the React app returns
            // `conversationFolderItems: [{ conversationId }]`. Accept the
            // older flattened fields too, but project the live contract first.
            let items = folder
                .get("conversationFolderItems")
                .or_else(|| folder.get("conversationIds"))
                .or_else(|| folder.get("conversation_ids"))
                .and_then(Value::as_array);
            let ids = if matches!(kind, SectionKind::MutedChats | SectionKind::MeetingChats) {
                Vec::new()
            } else {
                items
                    .into_iter()
                    .flatten()
                    .filter_map(|item| {
                        item.as_str().or_else(|| {
                            item.get("conversationId")
                                .or_else(|| item.get("conversation_id"))
                                .and_then(Value::as_str)
                        })
                    })
                    .filter(|id| {
                        (id.starts_with("19:") && !id.ends_with("@thread.tacv2"))
                            || *id == "48:notes"
                    })
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            let expanded = folder
                .get("isExpanded")
                .or_else(|| folder.get("expanded"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let rank = order.get(&id).copied().unwrap_or(usize::MAX);
            Some((
                rank,
                ChatSection {
                    id,
                    title,
                    kind,
                    expanded,
                    chat_ids: ids,
                },
            ))
        })
        .collect::<Vec<_>>();
    raw.sort_by_key(|(rank, _)| *rank);
    let mut assigned = HashSet::new();
    let mut sections = Vec::with_capacity(raw.len());
    for (_, mut section) in raw {
        if section.kind == SectionKind::Conversations {
            section.chat_ids.clear();
        } else {
            section.chat_ids.retain(|id| assigned.insert(id.clone()));
        }
        sections.push(section);
    }
    Ok(sections)
}
