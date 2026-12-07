use std::{future::Future, pin::Pin};

use tokio::sync::Mutex;

use crate::{
    domain::chat_section::{ChatSection, SectionChange},
    errors::AppError,
    infrastructure::local::database::Database,
};

pub type SectionsFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<ChatSection>, AppError>> + Send + 'a>>;

pub trait ChatSectionsRemote: Send + Sync {
    fn list(&self) -> SectionsFuture<'_>;
    fn change(&self, change: SectionChange) -> SectionsFuture<'_>;
}

pub struct ChatSections<R> {
    remote: R,
    database: Database,
    operation: Mutex<()>,
}

impl<R: ChatSectionsRemote> ChatSections<R> {
    pub fn new(remote: R, database: Database) -> Self {
        Self {
            remote,
            database,
            operation: Mutex::new(()),
        }
    }

    pub async fn cached(&self) -> Result<Option<Vec<ChatSection>>, AppError> {
        self.database.cached_chat_sections().await
    }

    pub async fn list(&self) -> Result<Vec<ChatSection>, AppError> {
        let _operation = self.operation.lock().await;
        let sections = self.remote.list().await?;
        if sections.is_empty()
            && self
                .database
                .cached_chat_sections()
                .await?
                .is_some_and(|cached| !cached.is_empty())
        {
            return Err(AppError::new(
                "teams_sections_empty_snapshot",
                "O Teams retornou uma lista vazia de seções. Mantive as seções locais anteriores.",
            ));
        }
        self.database.save_chat_sections(sections.clone()).await?;
        Ok(sections)
    }

    pub async fn change(&self, mut change: SectionChange) -> Result<Vec<ChatSection>, AppError> {
        match &mut change {
            SectionChange::Create { name } => validate_name(name)?,
            SectionChange::Rename { section_id, name } => {
                validate_id(section_id)?;
                validate_name(name)?;
            }
            SectionChange::Delete { section_id } => validate_id(section_id)?,
            SectionChange::MoveSection {
                section_id,
                target_id,
            } => {
                validate_id(section_id)?;
                validate_id(target_id)?;
            }
            SectionChange::MoveChat {
                chat_id,
                section_id,
                anchor,
            } => {
                validate_id(chat_id)?;
                if let Some(id) = section_id {
                    validate_id(id)?;
                }
                if let Some(anchor) = anchor {
                    validate_id(&anchor.chat_id)?;
                }
            }
        }
        let _operation = self.operation.lock().await;
        let sections = self.remote.change(change).await?;
        self.database.save_chat_sections(sections.clone()).await?;
        Ok(sections)
    }
}

fn validate_name(name: &mut String) -> Result<(), AppError> {
    *name = name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 50 || name.chars().any(char::is_control) {
        return Err(AppError::new(
            "section_name_invalid",
            "Informe um nome de até 50 caracteres.",
        ));
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), AppError> {
    if id.trim().is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
        return Err(AppError::new(
            "section_id_invalid",
            "A seção ou conversa informada é inválida.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{domain::chat_section::SectionKind, infrastructure::local::database::Database};

    struct StaticSections(Vec<ChatSection>);

    impl ChatSectionsRemote for StaticSections {
        fn list(&self) -> SectionsFuture<'_> {
            Box::pin(async { Ok(self.0.clone()) })
        }

        fn change(&self, _change: SectionChange) -> SectionsFuture<'_> {
            Box::pin(async { Ok(self.0.clone()) })
        }
    }

    fn section(id: &str) -> ChatSection {
        ChatSection {
            id: id.into(),
            title: id.into(),
            kind: SectionKind::Custom,
            expanded: true,
            chat_ids: vec!["19:chat@thread.v2".into()],
        }
    }

    #[tokio::test]
    async fn an_empty_remote_snapshot_does_not_erase_nonempty_local_sections() {
        let path = std::env::temp_dir().join(format!(
            "superior-teams-sections-{}.turso",
            uuid::Uuid::new_v4()
        ));
        let database = Database::open(&path).unwrap();
        database
            .save_chat_sections(vec![section("Projeto")])
            .await
            .unwrap();
        let service = ChatSections::new(StaticSections(Vec::new()), database.clone());

        let result = service.list().await;
        assert!(result.is_err());
        let cached = service.cached().await.unwrap().unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].title, "Projeto");

        drop(service);
        drop(database);
        let _ = std::fs::remove_file(path);
    }
}
