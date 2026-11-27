use std::{collections::HashSet, sync::Arc};

use chatsvc::{
    Error as ChatSvcError, Pins,
    pins::{FolderKind, Folders},
};

use crate::{
    application::chat_sections::{ChatSectionsRemote, SectionsFuture},
    domain::chat_section::{ChatSection, SectionChange, SectionKind},
    errors::AppError,
    infrastructure::security::auth_service::{AuthService, map_session_error},
};

pub struct ChatServiceSections {
    auth: Arc<AuthService>,
}

impl ChatServiceSections {
    pub fn new(auth: Arc<AuthService>) -> Self {
        Self { auth }
    }
}

impl ChatSectionsRemote for ChatServiceSections {
    fn list(&self) -> SectionsFuture<'_> {
        Box::pin(async {
            let session = self.auth.session().await?;
            Pins::new(&session)
                .folders()
                .await
                .map(project_sections)
                .map_err(map_error)
        })
    }

    fn change(&self, change: SectionChange) -> SectionsFuture<'_> {
        Box::pin(async move {
            let session = self.auth.session().await?;
            let pins = Pins::new(&session);
            let updated = match change {
                SectionChange::Create { name } => pins.create_folder(&name).await,
                SectionChange::Rename { section_id, name } => {
                    pins.rename_folder(&section_id, &name).await
                }
                SectionChange::Delete { section_id } => pins.delete_folder(&section_id).await,
                SectionChange::MoveSection {
                    section_id,
                    target_id,
                } => pins.move_folder(&section_id, &target_id).await,
                SectionChange::MoveChat {
                    chat_id,
                    section_id,
                    anchor,
                } => {
                    pins.place_chat(
                        &chat_id,
                        section_id.as_deref(),
                        anchor
                            .as_ref()
                            .map(|anchor| (anchor.chat_id.as_str(), anchor.after)),
                    )
                    .await
                }
            };
            updated.map(project_sections).map_err(map_error)
        })
    }
}

fn project_sections(state: Folders) -> Vec<ChatSection> {
    let mut assigned = HashSet::new();
    state
        .folders
        .into_iter()
        .filter_map(|folder| {
            let (kind, title) = match folder.kind {
                FolderKind::Favorites => (SectionKind::Favorites, "Favoritos".into()),
                FolderKind::Recent => (SectionKind::Conversations, "Conversas".into()),
                FolderKind::UserCreated => (SectionKind::Custom, folder.name),
                _ => return None,
            };
            let chat_ids = if kind == SectionKind::Conversations {
                Vec::new()
            } else {
                folder
                    .conversation_ids
                    .into_iter()
                    .filter(|id| {
                        (id.starts_with("19:") && !id.ends_with("@thread.tacv2"))
                            || id == "48:notes"
                    })
                    .filter(|id| assigned.insert(id.clone()))
                    .collect()
            };
            Some(ChatSection {
                id: folder.id,
                title,
                kind,
                expanded: folder.expanded,
                chat_ids,
            })
        })
        .collect()
}

fn map_error(error: ChatSvcError) -> AppError {
    match error {
        ChatSvcError::Session(session::Error::Api { status: 403, .. })
        | ChatSvcError::AccessDenied => AppError::new(
            "teams_sections_forbidden",
            "O Teams não permitiu acessar ou alterar as seções desta conta.",
        ),
        ChatSvcError::Session(error) => map_session_error(error),
        ChatSvcError::UnknownFolder(_) | ChatSvcError::VersionConflict => AppError::new(
            "teams_sections_conflict",
            "As seções mudaram no Teams. Atualize a lista e tente novamente.",
        ),
        ChatSvcError::SystemFolder(_) => AppError::new(
            "teams_sections_system",
            "Essa seção padrão não pode ser excluída ou renomeada.",
        ),
        _ => AppError::new(
            "teams_sections_unavailable",
            "Não foi possível sincronizar as seções do Teams.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chatsvc::pins::Folder;

    #[test]
    fn projects_favorites_custom_order_and_chat_membership_without_reordering() {
        let projected = project_sections(Folders {
            hierarchy_version: 12,
            order: vec!["favorite-id".into(), "custom-id".into(), "recent-id".into()],
            folders: vec![
                Folder {
                    id: "favorite-id".into(),
                    name: "Pins".into(),
                    kind: FolderKind::Favorites,
                    expanded: true,
                    conversation_ids: vec!["19:favorite@thread.v2".into(), "48:notes".into()],
                },
                Folder {
                    id: "custom-id".into(),
                    name: "Projeto".into(),
                    kind: FolderKind::UserCreated,
                    expanded: false,
                    conversation_ids: vec!["19:custom@thread.v2".into()],
                },
                Folder {
                    id: "recent-id".into(),
                    name: String::new(),
                    kind: FolderKind::Recent,
                    expanded: true,
                    conversation_ids: vec!["19:favorite@thread.v2".into()],
                },
            ],
        });

        assert_eq!(projected.len(), 3);
        assert_eq!(projected[0].kind, SectionKind::Favorites);
        assert_eq!(projected[0].chat_ids, ["19:favorite@thread.v2", "48:notes"]);
        assert_eq!(projected[1].title, "Projeto");
        assert!(!projected[1].expanded);
        assert_eq!(projected[1].chat_ids, ["19:custom@thread.v2"]);
        assert_eq!(projected[2].kind, SectionKind::Conversations);
        assert!(projected[2].chat_ids.is_empty());
    }
}
