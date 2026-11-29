use crate::{
    application::teams_remote::TeamsRemote,
    domain::{
        message::{
            Conversation, DELETED_MESSAGE_LABEL, Message, MessagePage, MessageReaction,
            reaction_unicode,
        },
        message_content::MAX_MESSAGE_IMAGE_BYTES,
        teams::{
            ChannelFilesPage, ChannelMention, ChannelMentionKind, ChannelMessage,
            ChannelMessagePage, ChannelReply, ChannelReplyPage, TeamChannelPage, TeamMemberPage,
            TeamSettings, TeamsCatalog,
        },
    },
    errors::AppError,
    infrastructure::local::database::Database,
};
use url::Url;

const PAGE_SIZE: usize = 50;
const MAX_TEAMS: usize = 500;

#[derive(Clone)]
pub struct TeamsEngine<R: TeamsRemote> {
    database: Database,
    remote: R,
}

impl<R: TeamsRemote> TeamsEngine<R> {
    pub fn new(database: Database, remote: R) -> Self {
        Self { database, remote }
    }

    pub async fn joined_teams(&self) -> Result<TeamsCatalog, AppError> {
        self.validate_current_user().await?;
        let mut catalog = self.remote.joined_teams().await?;
        catalog.items.sort_by(|left, right| {
            left.display_name
                .to_lowercase()
                .cmp(&right.display_name.to_lowercase())
        });
        if catalog.items.len() > MAX_TEAMS {
            catalog.items.truncate(MAX_TEAMS);
            catalog.truncated = true;
        }
        Ok(catalog)
    }

    async fn canonicalize_channel_mentions(
        &self,
        team_id: &str,
        channel_id: &str,
        mentions: &mut [ChannelMention],
    ) -> Result<(), AppError> {
        if mentions
            .iter()
            .any(|mention| mention.kind == ChannelMentionKind::Team)
        {
            let teams = self.remote.joined_teams().await?;
            let team = teams
                .items
                .iter()
                .find(|team| team.id == team_id)
                .ok_or_else(|| {
                    AppError::new(
                        "channel_mention_team",
                        "A equipe mencionada não está disponível para esta conta.",
                    )
                })?;
            for mention in mentions
                .iter_mut()
                .filter(|mention| mention.kind == ChannelMentionKind::Team)
            {
                if mention.user_id != team_id {
                    return Err(AppError::new(
                        "channel_mention_team",
                        "A menção de equipe não corresponde a este canal.",
                    ));
                }
                mention.display_name = team.display_name.clone();
            }
        }
        if mentions
            .iter()
            .any(|mention| mention.kind == ChannelMentionKind::User)
        {
            let members = self
                .remote
                .channel_members(team_id.to_string(), channel_id.to_string(), None)
                .await?;
            for mention in mentions
                .iter_mut()
                .filter(|mention| mention.kind == ChannelMentionKind::User)
            {
                let member = members
                    .items
                    .iter()
                    .find(|member| member.user_id.as_deref() == Some(mention.user_id.as_str()))
                    .ok_or_else(|| {
                        AppError::new(
                            "channel_mention_member",
                            "A pessoa mencionada não pertence aos membros carregados deste canal.",
                        )
                    })?;
                mention.display_name = member.display_name.clone();
            }
        }
        Ok(())
    }

    pub async fn create_team(
        &self,
        requested_name: String,
        requested_description: String,
        requested_first_channel_name: Option<String>,
    ) -> Result<crate::domain::teams::Team, AppError> {
        let display_name = requested_name.trim();
        let description = requested_description.trim();
        let first_channel_name = requested_first_channel_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty());
        if display_name.is_empty()
            || display_name.chars().count() > 256
            || display_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "team_name",
                "O nome da equipe deve ter entre 1 e 256 caracteres.",
            ));
        }
        if description.chars().count() > 1024
            || description
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
        {
            return Err(AppError::new(
                "team_description",
                "A descrição da equipe deve ter até 1024 caracteres.",
            ));
        }
        if let Some(name) = first_channel_name {
            let invalid = name.is_empty()
                || name.chars().count() > 50
                || name.chars().any(char::is_control)
                || name.chars().any(|character| {
                    matches!(
                        character,
                        '~' | '#'
                            | '%'
                            | '&'
                            | '*'
                            | '{'
                            | '}'
                            | '+'
                            | '/'
                            | '\\'
                            | ':'
                            | '<'
                            | '>'
                            | '?'
                            | '|'
                            | '\''
                            | '"'
                    )
                })
                || name.starts_with('_')
                || name.starts_with('.')
                || name.ends_with('.');
            if invalid {
                return Err(AppError::new(
                    "channel_name",
                    "O canal inicial deve ter até 50 caracteres e não pode usar caracteres incompatíveis com a pasta de arquivos.",
                ));
            }
        }
        self.validate_current_user().await?;
        self.remote
            .create_team(
                display_name.to_string(),
                description.to_string(),
                first_channel_name.map(str::to_string),
            )
            .await
    }

    pub async fn update_team_details(
        &self,
        team_id: String,
        requested_name: String,
        requested_description: String,
    ) -> Result<(), AppError> {
        validate_id(&team_id, "team")?;
        let display_name = requested_name.trim();
        let description = requested_description.trim();
        if display_name.is_empty()
            || display_name.chars().count() > 256
            || display_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "team_name",
                "O nome da equipe deve ter entre 1 e 256 caracteres.",
            ));
        }
        if description.chars().count() > 1024
            || description
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
        {
            return Err(AppError::new(
                "team_description",
                "A descrição da equipe deve ter até 1024 caracteres.",
            ));
        }
        self.validate_current_user().await?;
        self.remote
            .update_team_details(team_id, display_name.to_string(), description.to_string())
            .await
    }

    pub async fn set_team_archived(&self, team_id: String, archived: bool) -> Result<(), AppError> {
        validate_id(&team_id, "team")?;
        self.validate_current_user().await?;
        self.remote.set_team_archived(team_id, archived).await
    }

    pub async fn set_channel_archived(
        &self,
        team_id: String,
        channel_id: String,
        archived: bool,
    ) -> Result<(), AppError> {
        validate_channel(&team_id, &channel_id)?;
        self.validate_current_user().await?;
        self.remote
            .set_channel_archived(team_id, channel_id, archived)
            .await
    }

    pub async fn team_settings(&self, team_id: String) -> Result<TeamSettings, AppError> {
        validate_id(&team_id, "team")?;
        self.validate_current_user().await?;
        self.remote.team_settings(team_id).await
    }

    pub async fn update_team_settings(
        &self,
        team_id: String,
        settings: TeamSettings,
    ) -> Result<(), AppError> {
        validate_id(&team_id, "team")?;
        self.validate_current_user().await?;
        self.remote.update_team_settings(team_id, settings).await
    }

    pub async fn team_members(
        &self,
        team_id: String,
        cursor: Option<String>,
    ) -> Result<TeamMemberPage, AppError> {
        validate_id(&team_id, "team")?;
        self.validate_current_user().await?;
        self.remote.team_members(team_id, cursor).await
    }

    pub async fn team_tags(
        &self,
        team_id: String,
    ) -> Result<crate::domain::teams::TeamTagCollection, AppError> {
        validate_id(&team_id, "team")?;
        self.validate_current_user().await?;
        self.remote.team_tags(team_id).await
    }

    pub async fn team_tag_members(
        &self,
        team_id: String,
        tag_id: String,
        cursor: Option<String>,
    ) -> Result<crate::domain::teams::TeamTagMemberPage, AppError> {
        validate_id(&team_id, "team")?;
        validate_id(&tag_id, "tag")?;
        self.validate_current_user().await?;
        self.remote.team_tag_members(team_id, tag_id, cursor).await
    }

    pub async fn create_team_tag(
        &self,
        team_id: String,
        requested_display_name: String,
        member_user_ids: Vec<String>,
    ) -> Result<crate::domain::teams::TeamTag, AppError> {
        validate_id(&team_id, "team")?;
        self.validate_current_user().await?;
        let display_name = requested_display_name.trim();
        if display_name.is_empty()
            || display_name.chars().count() > 40
            || display_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "team_tag_name",
                "O nome da tag deve ter entre 1 e 40 caracteres.",
            ));
        }
        let mut unique = std::collections::HashSet::new();
        let member_user_ids = member_user_ids
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| unique.insert(value.to_lowercase()))
            .collect::<Vec<_>>();
        if member_user_ids.is_empty() || member_user_ids.len() > 25 {
            return Err(AppError::new(
                "team_tag_members",
                "Selecione de 1 a 25 membros para criar a tag.",
            ));
        }
        if member_user_ids.iter().any(|value| {
            value.is_empty() || value.len() > 512 || value.chars().any(char::is_control)
        }) {
            return Err(AppError::new(
                "team_tag_members",
                "A lista de membros da tag contém um identificador inválido.",
            ));
        }
        self.remote
            .create_team_tag(team_id, display_name.to_string(), member_user_ids)
            .await
    }

    pub async fn update_team_tag(
        &self,
        team_id: String,
        tag_id: String,
        requested_display_name: String,
    ) -> Result<crate::domain::teams::TeamTag, AppError> {
        validate_id(&team_id, "team")?;
        validate_id(&tag_id, "tag")?;
        self.validate_current_user().await?;
        let display_name = requested_display_name.trim();
        if display_name.is_empty()
            || display_name.chars().count() > 40
            || display_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "team_tag_name",
                "O nome da tag deve ter entre 1 e 40 caracteres.",
            ));
        }
        self.remote
            .update_team_tag(team_id, tag_id, display_name.to_string())
            .await
    }

    pub async fn delete_team_tag(&self, team_id: String, tag_id: String) -> Result<(), AppError> {
        validate_id(&team_id, "team")?;
        validate_id(&tag_id, "tag")?;
        self.validate_current_user().await?;
        self.remote.delete_team_tag(team_id, tag_id).await
    }

    pub async fn remove_team_tag_member(
        &self,
        team_id: String,
        tag_id: String,
        member_id: String,
    ) -> Result<(), AppError> {
        validate_id(&team_id, "team")?;
        validate_id(&tag_id, "tag")?;
        validate_id(&member_id, "tag member")?;
        self.validate_current_user().await?;
        self.remote
            .remove_team_tag_member(team_id, tag_id, member_id)
            .await
    }

    pub async fn add_team_member(
        &self,
        team_id: String,
        user_id: String,
    ) -> Result<crate::domain::teams::TeamMember, AppError> {
        validate_id(&team_id, "team")?;
        let is_directory_id = uuid::Uuid::parse_str(&user_id).is_ok();
        if !is_directory_id && !is_valid_user_principal_name(&user_id) {
            return Err(AppError::new(
                "team_member_user_id",
                "Selecione uma pessoa do diretório ou informe um UPN válido.",
            ));
        }
        self.validate_current_user().await?;
        if is_directory_id {
            if self
                .remote
                .team_member_exists(team_id.clone(), user_id.clone())
                .await?
            {
                return Err(AppError::new(
                    "team_member_already_exists",
                    "Esta pessoa já é membro da equipe.",
                ));
            }
        }
        self.remote.add_team_member(team_id, user_id).await
    }

    pub async fn invite_team_guest(
        &self,
        team_id: String,
        email: String,
    ) -> Result<crate::domain::teams::TeamMember, AppError> {
        validate_id(&team_id, "team")?;
        if !is_valid_user_principal_name(&email) {
            return Err(AppError::new(
                "team_guest_email",
                "Informe um endereço de e-mail válido para o convite.",
            ));
        }
        self.validate_current_user().await?;
        let guest_id = self
            .remote
            .invite_guest_to_organization(email.clone())
            .await?;
        match self.remote.add_team_member(team_id, guest_id).await {
            Ok(member) => Ok(member),
            Err(error) => Err(AppError::new(
                "team_guest_invited_membership_failed",
                format!(
                    "O convite para {email} foi enviado e a conta convidada foi criada, mas o Graph não adicionou a pessoa à equipe. Verifique a política de convidados e atualize os membros. Detalhe: {}",
                    error.message
                ),
            )),
        }
    }

    pub async fn promote_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> Result<crate::domain::teams::TeamMember, AppError> {
        validate_id(&team_id, "team")?;
        validate_id(&membership_id, "membership")?;
        let current_user_id = self.validate_current_user().await?;
        let member = self
            .remote
            .get_team_member(team_id.clone(), membership_id.clone())
            .await?;
        if member
            .roles
            .iter()
            .any(|role| role.eq_ignore_ascii_case("owner"))
        {
            return Err(AppError::new(
                "team_member_already_owner",
                "Esta pessoa já é proprietária da equipe.",
            ));
        }
        if member
            .roles
            .iter()
            .any(|role| role.eq_ignore_ascii_case("guest"))
        {
            return Err(AppError::new(
                "team_guest_cannot_be_owner",
                "Convidados não podem receber o papel de proprietário.",
            ));
        }
        if member
            .user_id
            .as_deref()
            .is_some_and(|user_id| user_id.eq_ignore_ascii_case(&current_user_id))
        {
            return Err(AppError::new(
                "team_member_self_promote",
                "Você não pode atribuir o papel de proprietário à própria conta.",
            ));
        }
        self.remote
            .promote_team_member(team_id, membership_id)
            .await
    }

    pub async fn remove_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> Result<(), AppError> {
        validate_id(&team_id, "team")?;
        validate_id(&membership_id, "membership")?;
        let current_user_id = self.validate_current_user().await?;
        let member = self
            .remote
            .get_team_member(team_id.clone(), membership_id.clone())
            .await?;
        if member
            .roles
            .iter()
            .any(|role| role.eq_ignore_ascii_case("owner"))
        {
            return Err(AppError::new(
                "team_member_owner",
                "Proprietários não podem ser removidos por esta ação.",
            ));
        }
        let member_user_id = member
            .user_id
            .as_deref()
            .filter(|user_id| !user_id.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "team_member_identity_missing",
                    "O Graph não retornou a identidade do membro; a remoção foi bloqueada.",
                )
            })?;
        if member_user_id.eq_ignore_ascii_case(&current_user_id) {
            return Err(AppError::new(
                "team_member_self_remove",
                "Você não pode remover sua própria conta por esta ação.",
            ));
        }
        self.remote.remove_team_member(team_id, membership_id).await
    }

    pub async fn channel_members(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
    ) -> Result<TeamMemberPage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        self.validate_current_user().await?;
        self.remote
            .channel_members(team_id, channel_id, cursor)
            .await
    }

    pub async fn shared_channel_teams(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
    ) -> Result<crate::domain::teams::SharedChannelTeamPage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        self.validate_current_user().await?;
        let membership_type = self
            .remote
            .channel_membership_type(team_id.clone(), channel_id.clone())
            .await?;
        if membership_type != "shared" {
            return Err(AppError::new(
                "channel_shared_teams",
                "A lista de equipes vinculadas está disponível apenas em canais compartilhados.",
            ));
        }
        self.remote
            .shared_channel_teams(team_id, channel_id, cursor)
            .await
    }

    pub async fn shared_channel_allowed_members(
        &self,
        team_id: String,
        channel_id: String,
        shared_team_id: String,
        cursor: Option<String>,
    ) -> Result<crate::domain::teams::SharedChannelAllowedMemberPage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        if uuid::Uuid::parse_str(&shared_team_id).is_err() {
            return Err(AppError::new(
                "channel_shared_team_id",
                "A equipe vinculada ao canal não tem um identificador válido.",
            ));
        }
        self.validate_current_user().await?;
        let membership_type = self
            .remote
            .channel_membership_type(team_id.clone(), channel_id.clone())
            .await?;
        if membership_type != "shared" {
            return Err(AppError::new(
                "channel_shared_teams",
                "A lista de membros permitidos está disponível apenas em canais compartilhados.",
            ));
        }
        self.remote
            .shared_channel_allowed_members(team_id, channel_id, shared_team_id, cursor)
            .await
    }

    pub async fn unshare_channel_from_team(
        &self,
        team_id: String,
        channel_id: String,
        shared_team_id: String,
    ) -> Result<(), AppError> {
        validate_channel(&team_id, &channel_id)?;
        if uuid::Uuid::parse_str(&shared_team_id).is_err() {
            return Err(AppError::new(
                "channel_shared_team_id",
                "A equipe vinculada ao canal não tem um identificador válido.",
            ));
        }
        self.validate_current_user().await?;
        let membership_type = self
            .remote
            .channel_membership_type(team_id.clone(), channel_id.clone())
            .await?;
        if membership_type != "shared" {
            return Err(AppError::new(
                "channel_shared_teams",
                "Só é possível remover o vínculo de uma equipe em um canal compartilhado.",
            ));
        }
        self.remote
            .unshare_channel_from_team(team_id, channel_id, shared_team_id)
            .await
    }

    pub async fn add_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        user_id: String,
    ) -> Result<crate::domain::teams::TeamMember, AppError> {
        validate_channel(&team_id, &channel_id)?;
        let is_directory_id = uuid::Uuid::parse_str(&user_id).is_ok();
        if !is_directory_id && !is_valid_user_principal_name(&user_id) {
            return Err(AppError::new(
                "channel_member_user_id",
                "Informe uma pessoa selecionada no diretório ou um UPN válido.",
            ));
        }
        self.validate_current_user().await?;
        self.require_managed_channel(&team_id, &channel_id).await?;
        if is_directory_id
            && self
                .remote
                .channel_member_has_access(team_id.clone(), channel_id.clone(), user_id.clone())
                .await?
        {
            return Err(AppError::new(
                "channel_member_already_has_access",
                "Esta pessoa já tem acesso direto ou indireto ao canal.",
            ));
        }
        self.remote
            .add_channel_member(team_id, channel_id, user_id)
            .await
    }

    pub async fn remove_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> Result<(), AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&membership_id, "membership")?;
        let current_user_id = self.validate_current_user().await?;
        self.require_managed_channel(&team_id, &channel_id).await?;
        let member = self
            .remote
            .get_channel_member(team_id.clone(), channel_id.clone(), membership_id.clone())
            .await?;
        if member.is_indirect {
            return Err(AppError::new(
                "channel_member_indirect",
                "A associação indireta vem de uma equipe compartilhada e não pode ser removida daqui.",
            ));
        }
        if member
            .roles
            .iter()
            .any(|role| role.eq_ignore_ascii_case("owner"))
        {
            return Err(AppError::new(
                "channel_member_owner",
                "Proprietários do canal não podem ser removidos por esta ação.",
            ));
        }
        let member_user_id = member
            .user_id
            .as_deref()
            .filter(|user_id| !user_id.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "channel_member_identity_missing",
                    "O Graph não retornou a identidade do membro; a remoção foi bloqueada.",
                )
            })?;
        if member_user_id.eq_ignore_ascii_case(&current_user_id) {
            return Err(AppError::new(
                "channel_member_self_remove",
                "Você não pode remover sua própria conta por esta ação.",
            ));
        }
        self.remote
            .remove_channel_member(team_id, channel_id, membership_id)
            .await
    }

    pub async fn promote_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> Result<crate::domain::teams::TeamMember, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&membership_id, "membership")?;
        let current_user_id = self.validate_current_user().await?;
        self.require_managed_channel(&team_id, &channel_id).await?;
        let member = self
            .remote
            .get_channel_member(team_id.clone(), channel_id.clone(), membership_id.clone())
            .await?;
        if member.is_indirect {
            return Err(AppError::new(
                "channel_member_indirect",
                "Membros com acesso indireto não podem receber um papel direto neste canal.",
            ));
        }
        if member
            .roles
            .iter()
            .any(|role| role.eq_ignore_ascii_case("owner"))
        {
            return Err(AppError::new(
                "channel_member_already_owner",
                "Esta pessoa já é proprietária do canal.",
            ));
        }
        if member
            .roles
            .iter()
            .any(|role| role.eq_ignore_ascii_case("guest"))
        {
            return Err(AppError::new(
                "channel_guest_cannot_be_owner",
                "Convidados não podem receber o papel de proprietário do canal.",
            ));
        }
        let member_user_id = member
            .user_id
            .as_deref()
            .filter(|user_id| !user_id.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "channel_member_identity_missing",
                    "O Graph não retornou a identidade do membro; a promoção foi bloqueada.",
                )
            })?;
        if member_user_id.eq_ignore_ascii_case(&current_user_id) {
            return Err(AppError::new(
                "channel_member_self_promote",
                "Você não pode atribuir o papel de proprietário à própria conta.",
            ));
        }
        self.remote
            .promote_channel_member(team_id, channel_id, membership_id)
            .await
    }

    async fn require_managed_channel(
        &self,
        team_id: &str,
        channel_id: &str,
    ) -> Result<String, AppError> {
        let membership_type = self
            .remote
            .channel_membership_type(team_id.to_string(), channel_id.to_string())
            .await?;
        if !matches!(membership_type.as_str(), "private" | "shared") {
            return Err(AppError::new(
                "channel_membership_type",
                "A associação de um canal padrão é herdada da equipe e não pode ser alterada aqui.",
            ));
        }
        Ok(membership_type)
    }

    pub async fn channels(
        &self,
        team_id: String,
        cursor: Option<String>,
    ) -> Result<TeamChannelPage, AppError> {
        validate_id(&team_id, "team")?;
        self.validate_current_user().await?;
        let page = self.remote.channels(team_id, cursor).await?;
        let conversations = page
            .items
            .iter()
            .map(|channel| Conversation {
                id: channel_history_id(&channel.team_id, &channel.id),
                title: channel.display_name.clone(),
                preview: String::new(),
                last_message_at: None,
                effective_activity_at: None,
                catalog_order: None,
                is_active_meeting: None,
                chat_type: "channel".to_string(),
                is_unread: None,
                avatar_members: Vec::new(),
                has_custom_avatar: false,
                avatar_photo_ref: None,
                activity_moves_chat: None,
            })
            .collect();
        self.database
            .save_channel_conversations(conversations)
            .await?;
        Ok(page)
    }

    pub async fn pinned_channel_ids(&self) -> Result<Vec<String>, AppError> {
        self.validate_current_user().await?;
        self.remote.pinned_channel_ids().await
    }

    pub async fn set_channel_pinned(
        &self,
        channel_id: String,
        pinned: bool,
    ) -> Result<Vec<String>, AppError> {
        validate_id(&channel_id, "channel")?;
        self.validate_current_user().await?;
        self.remote.set_channel_pinned(channel_id, pinned).await
    }

    pub async fn create_channel(
        &self,
        team_id: String,
        requested_name: String,
        membership_type: String,
    ) -> Result<crate::domain::teams::TeamChannel, AppError> {
        validate_id(&team_id, "team")?;
        let display_name = requested_name.trim();
        let has_files_folder_unsupported_character = display_name.chars().any(|character| {
            matches!(
                character,
                '~' | '#'
                    | '%'
                    | '&'
                    | '*'
                    | '{'
                    | '}'
                    | '+'
                    | '/'
                    | '\\'
                    | ':'
                    | '<'
                    | '>'
                    | '?'
                    | '|'
                    | '\''
                    | '"'
            )
        });
        if display_name.is_empty()
            || display_name.chars().count() > 50
            || display_name.chars().any(char::is_control)
            || has_files_folder_unsupported_character
            || display_name.starts_with('_')
            || display_name.starts_with('.')
            || display_name.ends_with('.')
        {
            return Err(AppError::new(
                "channel_name",
                "O nome deve ter até 50 caracteres, não pode iniciar com _ ou . nem terminar com ., e não pode conter ~ # % & * { } + / \\ : < > ? | ' ou \".",
            ));
        }
        if !matches!(membership_type.as_str(), "standard" | "private" | "shared") {
            return Err(AppError::new(
                "channel_membership_type",
                "Escolha um canal padrão, privado ou compartilhado.",
            ));
        }
        let owner_user_id = self.validate_current_user().await?;
        if matches!(membership_type.as_str(), "private" | "shared")
            && uuid::Uuid::parse_str(&owner_user_id).is_err()
        {
            return Err(AppError::new(
                "channel_owner_identity",
                "Não foi possível identificar sua conta para criar o canal restrito.",
            ));
        }
        let channel = self
            .remote
            .create_channel(
                team_id,
                display_name.to_string(),
                membership_type,
                owner_user_id,
            )
            .await?;
        self.database
            .save_channel_conversations(vec![Conversation {
                id: channel_history_id(&channel.team_id, &channel.id),
                title: channel.display_name.clone(),
                preview: String::new(),
                last_message_at: None,
                effective_activity_at: None,
                catalog_order: None,
                is_active_meeting: None,
                chat_type: "channel".to_string(),
                is_unread: None,
                avatar_members: Vec::new(),
                has_custom_avatar: false,
                avatar_photo_ref: None,
                activity_moves_chat: None,
            }])
            .await?;
        Ok(channel)
    }

    pub async fn rename_channel(
        &self,
        team_id: String,
        channel_id: String,
        requested_name: String,
        requested_description: String,
    ) -> Result<crate::domain::teams::TeamChannel, AppError> {
        validate_channel(&team_id, &channel_id)?;
        let display_name = requested_name.trim();
        let description = requested_description.trim();
        let has_files_folder_unsupported_character = display_name.chars().any(|character| {
            matches!(
                character,
                '~' | '#'
                    | '%'
                    | '&'
                    | '*'
                    | '{'
                    | '}'
                    | '+'
                    | '/'
                    | '\\'
                    | ':'
                    | '<'
                    | '>'
                    | '?'
                    | '|'
                    | '\''
                    | '"'
            )
        });
        if display_name.is_empty()
            || display_name.chars().count() > 50
            || display_name.chars().any(char::is_control)
            || has_files_folder_unsupported_character
            || display_name.starts_with('_')
            || display_name.starts_with('.')
            || display_name.ends_with('.')
        {
            return Err(AppError::new(
                "channel_name",
                "O nome deve ter até 50 caracteres, não pode iniciar com _ ou . nem terminar com ., e não pode conter ~ # % & * { } + / \\ : < > ? | ' ou \".",
            ));
        }
        if description.chars().count() > 1024
            || description
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
        {
            return Err(AppError::new(
                "channel_description",
                "A descrição do canal deve ter até 1024 caracteres.",
            ));
        }
        self.validate_current_user().await?;
        let channel = self
            .remote
            .rename_channel(
                team_id,
                channel_id,
                display_name.to_string(),
                description.to_string(),
            )
            .await?;
        self.database
            .save_channel_conversations(vec![Conversation {
                id: channel_history_id(&channel.team_id, &channel.id),
                title: channel.display_name.clone(),
                preview: String::new(),
                last_message_at: None,
                effective_activity_at: None,
                catalog_order: None,
                is_active_meeting: None,
                chat_type: "channel".to_string(),
                is_unread: None,
                avatar_members: Vec::new(),
                has_custom_avatar: false,
                avatar_photo_ref: None,
                activity_moves_chat: None,
            }])
            .await?;
        Ok(channel)
    }

    pub async fn delete_channel(
        &self,
        team_id: String,
        channel_id: String,
    ) -> Result<(), AppError> {
        validate_channel(&team_id, &channel_id)?;
        self.validate_current_user().await?;
        self.remote.delete_channel(team_id, channel_id).await
    }

    pub async fn channel_files(
        &self,
        team_id: String,
        channel_id: String,
        drive_id: Option<String>,
        folder_id: Option<String>,
        folder_name: Option<String>,
        cursor: Option<String>,
    ) -> Result<ChannelFilesPage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        if let Some(value) = drive_id.as_deref() {
            validate_id(value, "biblioteca de arquivos")?;
        }
        if let Some(value) = folder_id.as_deref() {
            validate_id(value, "pasta de arquivos")?;
        }
        if folder_name
            .as_deref()
            .is_some_and(|value| value.chars().count() > 255 || value.chars().any(char::is_control))
        {
            return Err(AppError::new(
                "channel_files_location",
                "O nome da pasta selecionada é inválido.",
            ));
        }
        self.validate_current_user().await?;
        self.remote
            .channel_files(
                team_id,
                channel_id,
                drive_id,
                folder_id,
                folder_name,
                cursor,
            )
            .await
    }

    pub async fn channel_tabs(
        &self,
        team_id: String,
        channel_id: String,
    ) -> Result<Vec<crate::domain::teams::TeamChannelTab>, AppError> {
        validate_channel(&team_id, &channel_id)?;
        self.validate_current_user().await?;
        self.remote.channel_tabs(team_id, channel_id).await
    }

    pub async fn delete_channel_tab(
        &self,
        team_id: String,
        channel_id: String,
        tab_id: String,
    ) -> Result<(), AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&tab_id, "guia")?;
        self.validate_current_user().await?;
        self.remote
            .delete_channel_tab(team_id, channel_id, tab_id)
            .await
    }

    pub async fn add_channel_website_tab(
        &self,
        team_id: String,
        channel_id: String,
        display_name: String,
        website_url: String,
    ) -> Result<crate::domain::teams::TeamChannelTab, AppError> {
        validate_channel(&team_id, &channel_id)?;
        let display_name = display_name.trim();
        if display_name.is_empty()
            || display_name.chars().count() > 50
            || display_name.chars().any(char::is_control)
        {
            return Err(AppError::new(
                "channel_tab_name",
                "O nome da guia deve ter de 1 a 50 caracteres sem controles.",
            ));
        }
        let website_url = website_url.trim();
        if website_url.len() > 2048 {
            return Err(AppError::new(
                "channel_tab_url",
                "O endereço do site é muito longo.",
            ));
        }
        let parsed_url = Url::parse(website_url)
            .map_err(|_| AppError::new("channel_tab_url", "Informe um endereço HTTPS válido."))?;
        if parsed_url.scheme() != "https"
            || parsed_url.host_str().is_none()
            || !parsed_url.username().is_empty()
            || parsed_url.password().is_some()
            || parsed_url.fragment().is_some()
        {
            return Err(AppError::new(
                "channel_tab_url",
                "A guia de site precisa usar HTTPS, sem credenciais ou fragmento.",
            ));
        }
        self.validate_current_user().await?;
        self.remote
            .add_channel_website_tab(
                team_id,
                channel_id,
                display_name.to_owned(),
                parsed_url.to_string(),
            )
            .await
    }

    pub async fn cached_channel_messages(
        &self,
        team_id: String,
        channel_id: String,
    ) -> Result<ChannelMessagePage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        self.validate_current_user().await?;
        let page = self
            .database
            .latest_messages(channel_history_id(&team_id, &channel_id), PAGE_SIZE)
            .await?;
        Ok(channel_page(page, &team_id, &channel_id))
    }

    pub async fn channel_hosted_image(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: Option<String>,
        message_id: String,
        hosted_id: String,
    ) -> Result<Vec<u8>, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&message_id, "mensagem")?;
        validate_id(&hosted_id, "imagem")?;
        if let Some(parent_id) = parent_message_id.as_deref() {
            validate_id(parent_id, "mensagem pai")?;
        }
        let history_id = channel_history_id(&team_id, &channel_id);
        let referenced =
            if let Some(parent_id) = parent_message_id.as_deref() {
                self.database
                    .get_channel_reply(history_id, parent_id.to_string(), message_id.clone())
                    .await?
                    .filter(|reply| reply.delivery_state != "deleted")
                    .is_some_and(|reply| {
                        reply.reactions.iter().any(|reaction| {
                            reaction.custom_content_id.as_deref() == Some(&hosted_id)
                        })
                    })
            } else {
                self.database
                    .get_message(history_id, message_id.clone())
                    .await?
                    .filter(|message| message.delivery_state != "deleted")
                    .is_some_and(|message| {
                        message.reactions.iter().any(|reaction| {
                            reaction.custom_content_id.as_deref() == Some(&hosted_id)
                        })
                    })
            };
        if !referenced {
            return Err(AppError::new(
                "channel_image_unavailable",
                "A imagem não pertence a uma reação disponível neste canal.",
            ));
        }
        let bytes = self
            .remote
            .channel_hosted_image(
                team_id,
                channel_id,
                parent_message_id,
                message_id,
                hosted_id,
            )
            .await?;
        if bytes.len() > MAX_MESSAGE_IMAGE_BYTES {
            return Err(AppError::new(
                "channel_image_invalid",
                "A imagem excede o limite permitido.",
            ));
        }
        Ok(bytes)
    }

    pub async fn sync_channel_messages(
        &self,
        team_id: String,
        channel_id: String,
        channel_title: String,
    ) -> Result<ChannelMessagePage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        self.ensure_channel_conversation(&history_id, channel_title)
            .await?;

        let page = self
            .remote
            .channel_messages(team_id.clone(), channel_id.clone(), None, current_user_id)
            .await?;
        self.database
            .save_graph_messages(
                page.items
                    .into_iter()
                    .map(|message| as_local_message(message, &history_id))
                    .collect(),
            )
            .await?;
        if !self
            .database
            .older_pagination_initialized(history_id.clone())
            .await?
        {
            self.database
                .save_older_next_link(history_id.clone(), page.next_link)
                .await?;
        }
        let latest = self.database.latest_messages(history_id, PAGE_SIZE).await?;
        Ok(channel_page(latest, &team_id, &channel_id))
    }

    pub async fn load_older_channel_messages(
        &self,
        team_id: String,
        channel_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<ChannelMessagePage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let mut page = self
            .database
            .messages_before(
                history_id.clone(),
                before_created_at.clone(),
                before_id.clone(),
                PAGE_SIZE,
            )
            .await?;
        if page.items.len() < PAGE_SIZE {
            if let Some(next_link) = self
                .database
                .get_older_next_link(history_id.clone())
                .await?
            {
                let remote = self
                    .remote
                    .channel_messages(
                        team_id.clone(),
                        channel_id.clone(),
                        Some(next_link),
                        current_user_id,
                    )
                    .await?;
                self.database
                    .save_graph_messages(
                        remote
                            .items
                            .into_iter()
                            .map(|message| as_local_message(message, &history_id))
                            .collect(),
                    )
                    .await?;
                self.database
                    .save_older_next_link(history_id.clone(), remote.next_link)
                    .await?;
                page = self
                    .database
                    .messages_before(history_id, before_created_at, before_id, PAGE_SIZE)
                    .await?;
            }
        }
        Ok(channel_page(page, &team_id, &channel_id))
    }

    pub async fn cached_channel_replies(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
    ) -> Result<ChannelReplyPage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&parent_message_id, "message")?;
        self.validate_current_user().await?;
        self.database
            .latest_channel_replies(
                channel_history_id(&team_id, &channel_id),
                parent_message_id,
                PAGE_SIZE,
            )
            .await
    }

    pub async fn sync_channel_replies(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
    ) -> Result<ChannelReplyPage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&parent_message_id, "message")?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        if self
            .database
            .get_message(history_id.clone(), parent_message_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "channel_thread_missing",
                "A mensagem principal não está mais no histórico local do canal.",
            ));
        }
        let page = self
            .remote
            .channel_replies(
                team_id,
                channel_id,
                parent_message_id.clone(),
                None,
                current_user_id,
            )
            .await?;
        self.database
            .save_channel_replies(history_id.clone(), parent_message_id.clone(), page.items)
            .await?;
        if !self
            .database
            .channel_thread_pagination_initialized(history_id.clone(), parent_message_id.clone())
            .await?
        {
            self.database
                .save_channel_thread_next_link(
                    history_id.clone(),
                    parent_message_id.clone(),
                    page.next_link,
                )
                .await?;
        }
        self.database
            .latest_channel_replies(history_id, parent_message_id, PAGE_SIZE)
            .await
    }

    pub async fn load_older_channel_replies(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        before_created_at: String,
        before_id: String,
    ) -> Result<ChannelReplyPage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&parent_message_id, "message")?;
        validate_id(&before_id, "reply")?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let mut page = self
            .database
            .channel_replies_before(
                history_id.clone(),
                parent_message_id.clone(),
                before_created_at.clone(),
                before_id.clone(),
                PAGE_SIZE,
            )
            .await?;
        if page.items.len() < PAGE_SIZE {
            if let Some(next_link) = self
                .database
                .channel_thread_next_link(history_id.clone(), parent_message_id.clone())
                .await?
            {
                let remote = self
                    .remote
                    .channel_replies(
                        team_id,
                        channel_id,
                        parent_message_id.clone(),
                        Some(next_link),
                        current_user_id,
                    )
                    .await?;
                self.database
                    .save_channel_replies(
                        history_id.clone(),
                        parent_message_id.clone(),
                        remote.items,
                    )
                    .await?;
                self.database
                    .save_channel_thread_next_link(
                        history_id.clone(),
                        parent_message_id.clone(),
                        remote.next_link,
                    )
                    .await?;
                page = self
                    .database
                    .channel_replies_before(
                        history_id,
                        parent_message_id,
                        before_created_at,
                        before_id,
                        PAGE_SIZE,
                    )
                    .await?;
            }
        }
        Ok(page)
    }

    pub async fn send_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        body: String,
        mut mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
    ) -> Result<ChannelReply, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&parent_message_id, "message")?;
        let leading_units = body.len() - body.trim_start().len();
        let leading_units = body[..leading_units].encode_utf16().count();
        let body = body.trim();
        if body.is_empty() || body.chars().count() > 20_000 {
            return Err(AppError::new(
                "channel_reply_body",
                "Escreva uma resposta de até 20.000 caracteres.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        for mention in &mut mentions {
            mention.start = mention.start.checked_sub(leading_units).ok_or_else(|| {
                AppError::new(
                    "channel_mention_range",
                    "A menção não corresponde à mensagem.",
                )
            })?;
        }
        self.canonicalize_channel_mentions(&team_id, &channel_id, &mut mentions)
            .await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        if self
            .database
            .get_message(history_id.clone(), parent_message_id.clone())
            .await?
            .is_none()
        {
            return Err(AppError::new(
                "channel_thread_missing",
                "A mensagem principal não está mais no histórico local do canal.",
            ));
        }
        let reply = self
            .remote
            .send_channel_reply(
                team_id,
                channel_id,
                parent_message_id.clone(),
                body.to_string(),
                mentions,
                is_important,
                is_urgent,
                current_user_id,
            )
            .await?;
        self.database
            .save_channel_replies(history_id, parent_message_id, vec![reply.clone()])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_reply_cache_update_failed",
                    "O Graph publicou a resposta, mas o histórico local não foi atualizado.",
                )
            })?;
        Ok(reply)
    }

    pub async fn change_channel_message_reaction(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
    ) -> Result<ChannelMessage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&message_id, "message")?;
        let reaction_type = normalize_channel_reaction_type(reaction_type)?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let message = self
            .database
            .get_message(history_id.clone(), message_id.clone())
            .await?
            .filter(|message| message.delivery_state == "sent")
            .ok_or_else(|| {
                AppError::new(
                    "channel_message_not_reactable",
                    "Esta mensagem do canal não está disponível para receber uma reação.",
                )
            })?;
        validate_channel_reaction_action(&message.reactions, &reaction_type, remove)?;

        let updated = self
            .remote
            .change_channel_message_reaction(
                team_id,
                channel_id,
                message_id,
                reaction_type,
                remove,
                current_user_id,
            )
            .await?;
        self.database
            .save_graph_messages(vec![as_local_message(updated.clone(), &history_id)])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_reaction_cache_update_failed",
                    "O Graph confirmou a reação, mas o histórico local não foi atualizado.",
                )
            })?;
        Ok(updated)
    }

    pub async fn delete_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
    ) -> Result<ChannelMessage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&message_id, "message")?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let cached = self
            .database
            .get_message(history_id.clone(), message_id.clone())
            .await?
            .filter(|message| {
                message.is_mine
                    && message.sender_id.as_deref() == Some(current_user_id.as_str())
                    && message.delivery_state == "sent"
            })
            .ok_or_else(|| {
                AppError::new(
                    "channel_message_not_deletable",
                    "Só é possível excluir uma mensagem sua que ainda esteja disponível.",
                )
            })?;
        self.remote
            .delete_channel_message(team_id.clone(), channel_id.clone(), message_id)
            .await?;

        let deleted = ChannelMessage {
            id: cached.id,
            team_id,
            channel_id,
            sender_id: cached.sender_id,
            sender_name: cached.sender_name,
            body: DELETED_MESSAGE_LABEL.to_string(),
            created_at: cached.created_at,
            is_mine: true,
            delivery_state: "deleted".to_string(),
            is_important: cached.is_important,
            is_urgent: cached.is_urgent,
            reactions: Vec::new(),
            attachments: Vec::new(),
            content: Default::default(),
        };
        self.database
            .save_graph_messages(vec![as_local_message(deleted.clone(), &history_id)])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph excluiu a mensagem, mas o histórico local não foi atualizado. Atualize o canal.",
                )
            })?;
        Ok(deleted)
    }

    pub async fn edit_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
        body: String,
    ) -> Result<ChannelMessage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&message_id, "message")?;
        let body = body.trim();
        if body.is_empty() || body.chars().count() > 20_000 {
            return Err(AppError::new(
                "channel_message_body",
                "A mensagem deve conter até 20.000 caracteres.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let cached = self
            .database
            .get_message(history_id.clone(), message_id.clone())
            .await?
            .filter(|message| {
                message.is_mine
                    && message.sender_id.as_deref() == Some(current_user_id.as_str())
                    && message.delivery_state == "sent"
            })
            .ok_or_else(|| {
                AppError::new(
                    "channel_message_not_editable",
                    "Só é possível editar uma mensagem própria que ainda esteja disponível.",
                )
            })?;
        self.remote
            .edit_channel_message(
                team_id.clone(),
                channel_id.clone(),
                message_id,
                body.to_string(),
                cached.body.clone(),
                current_user_id,
            )
            .await?;

        let updated = ChannelMessage {
            id: cached.id,
            team_id,
            channel_id,
            sender_id: cached.sender_id,
            sender_name: cached.sender_name,
            body: body.to_string(),
            created_at: cached.created_at,
            is_mine: true,
            delivery_state: "sent".to_string(),
            is_important: cached.is_important,
            is_urgent: cached.is_urgent,
            reactions: cached.reactions,
            content: Default::default(),
            attachments: cached
                .content
                .attachments
                .into_iter()
                .filter_map(|attachment| serde_json::from_value(attachment).ok())
                .collect(),
        };
        self.database
            .save_graph_messages(vec![as_local_message(updated.clone(), &history_id)])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph editou a mensagem, mas o histórico local não foi atualizado. Atualize o canal.",
                )
            })?;
        Ok(updated)
    }

    pub async fn delete_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
    ) -> Result<ChannelReply, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&parent_message_id, "message")?;
        validate_id(&reply_id, "reply")?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let cached = self
            .database
            .get_channel_reply(
                history_id.clone(),
                parent_message_id.clone(),
                reply_id.clone(),
            )
            .await?
            .filter(|reply| {
                reply.is_mine
                    && reply.sender_id.as_deref() == Some(current_user_id.as_str())
                    && reply.delivery_state == "sent"
            })
            .ok_or_else(|| {
                AppError::new(
                    "channel_reply_not_deletable",
                    "Só é possível excluir uma resposta sua que ainda esteja disponível.",
                )
            })?;
        self.remote
            .delete_channel_reply(
                team_id.clone(),
                channel_id.clone(),
                parent_message_id.clone(),
                reply_id,
            )
            .await?;

        let deleted = ChannelReply {
            id: cached.id,
            team_id,
            channel_id,
            parent_message_id: cached.parent_message_id,
            sender_id: cached.sender_id,
            sender_name: cached.sender_name,
            body: DELETED_MESSAGE_LABEL.to_string(),
            created_at: cached.created_at,
            is_mine: true,
            delivery_state: "deleted".to_string(),
            is_important: cached.is_important,
            is_urgent: cached.is_urgent,
            reactions: Vec::new(),
            content: Default::default(),
        };
        self.database
            .save_channel_replies(history_id, parent_message_id, vec![deleted.clone()])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph excluiu a resposta, mas o histórico local não foi atualizado. Atualize a conversa.",
                )
            })?;
        Ok(deleted)
    }

    pub async fn edit_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
        body: String,
    ) -> Result<ChannelReply, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&parent_message_id, "message")?;
        validate_id(&reply_id, "reply")?;
        let body = body.trim();
        if body.is_empty() || body.chars().count() > 20_000 {
            return Err(AppError::new(
                "channel_reply_body",
                "A resposta deve conter até 20.000 caracteres.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let cached = self
            .database
            .get_channel_reply(
                history_id.clone(),
                parent_message_id.clone(),
                reply_id.clone(),
            )
            .await?
            .filter(|reply| {
                reply.is_mine
                    && reply.sender_id.as_deref() == Some(current_user_id.as_str())
                    && reply.delivery_state == "sent"
            })
            .ok_or_else(|| {
                AppError::new(
                    "channel_reply_not_editable",
                    "Só é possível editar uma resposta própria que ainda esteja disponível.",
                )
            })?;
        self.remote
            .edit_channel_reply(
                team_id.clone(),
                channel_id.clone(),
                parent_message_id.clone(),
                reply_id,
                body.to_string(),
                cached.body.clone(),
                current_user_id,
            )
            .await?;

        let updated = ChannelReply {
            id: cached.id,
            team_id,
            channel_id,
            parent_message_id: cached.parent_message_id,
            sender_id: cached.sender_id,
            sender_name: cached.sender_name,
            body: body.to_string(),
            created_at: cached.created_at,
            is_mine: true,
            delivery_state: "sent".to_string(),
            is_important: cached.is_important,
            is_urgent: cached.is_urgent,
            reactions: cached.reactions,
            content: Default::default(),
        };
        self.database
            .save_channel_replies(history_id, parent_message_id, vec![updated.clone()])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph editou a resposta, mas o histórico local não foi atualizado. Atualize a conversa.",
                )
            })?;
        Ok(updated)
    }

    pub async fn change_channel_reply_reaction(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
        reaction_type: String,
        remove: bool,
    ) -> Result<ChannelReply, AppError> {
        validate_channel(&team_id, &channel_id)?;
        validate_id(&parent_message_id, "message")?;
        validate_id(&reply_id, "reply")?;
        let reaction_type = normalize_channel_reaction_type(reaction_type)?;
        let current_user_id = self.validate_current_user().await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        let reply = self
            .database
            .get_channel_reply(
                history_id.clone(),
                parent_message_id.clone(),
                reply_id.clone(),
            )
            .await?
            .filter(|reply| reply.delivery_state == "sent")
            .ok_or_else(|| {
                AppError::new(
                    "channel_reply_not_reactable",
                    "Esta resposta não está disponível para receber uma reação.",
                )
            })?;
        validate_channel_reaction_action(&reply.reactions, &reaction_type, remove)?;

        let updated = self
            .remote
            .change_channel_reply_reaction(
                team_id,
                channel_id,
                parent_message_id.clone(),
                reply_id,
                reaction_type,
                remove,
                current_user_id,
            )
            .await?;
        self.database
            .save_channel_replies(history_id, parent_message_id, vec![updated.clone()])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_reaction_cache_update_failed",
                    "O Graph confirmou a reação, mas o histórico local não foi atualizado.",
                )
            })?;
        Ok(updated)
    }

    pub async fn send_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        channel_title: String,
        body: String,
        mut mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
    ) -> Result<ChannelMessage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        let leading_units = body.len() - body.trim_start().len();
        let leading_units = body[..leading_units].encode_utf16().count();
        let body = body.trim();
        if body.is_empty() || body.chars().count() > 20_000 {
            return Err(AppError::new(
                "channel_message_body",
                "Escreva uma mensagem de até 20.000 caracteres.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        for mention in &mut mentions {
            mention.start = mention.start.checked_sub(leading_units).ok_or_else(|| {
                AppError::new(
                    "channel_mention_range",
                    "A menção não corresponde à mensagem.",
                )
            })?;
        }
        self.canonicalize_channel_mentions(&team_id, &channel_id, &mut mentions)
            .await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        self.ensure_channel_conversation(&history_id, channel_title)
            .await?;
        let sent = self
            .remote
            .send_channel_message(
                team_id.clone(),
                channel_id.clone(),
                body.to_string(),
                mentions,
                is_important,
                is_urgent,
                current_user_id,
            )
            .await?;
        self.database
            .save_graph_messages(vec![as_local_message(sent.clone(), &history_id)])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph publicou a mensagem, mas o histórico local não foi atualizado. Atualize o canal antes de tentar enviar novamente.",
                )
            })?;
        self.database
            .update_conversation_preview(history_id, sent.body.clone(), sent.created_at.clone())
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph publicou a mensagem, mas o histórico local não foi atualizado. Atualize o canal antes de tentar enviar novamente.",
                )
            })?;
        Ok(sent)
    }

    pub async fn send_channel_file_message(
        &self,
        team_id: String,
        channel_id: String,
        channel_title: String,
        body: String,
        mut mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
        path: String,
        name: String,
    ) -> Result<ChannelMessage, AppError> {
        validate_channel(&team_id, &channel_id)?;
        let leading_units = body.len() - body.trim_start().len();
        let leading_units = body[..leading_units].encode_utf16().count();
        let body = body.trim();
        if body.chars().count() > 20_000 {
            return Err(AppError::new(
                "channel_message_body",
                "A mensagem pode ter até 20.000 caracteres.",
            ));
        }
        let current_user_id = self.validate_current_user().await?;
        for mention in &mut mentions {
            mention.start = mention.start.checked_sub(leading_units).ok_or_else(|| {
                AppError::new(
                    "channel_mention_range",
                    "A menção não corresponde à mensagem.",
                )
            })?;
        }
        self.canonicalize_channel_mentions(&team_id, &channel_id, &mut mentions)
            .await?;
        let history_id = channel_history_id(&team_id, &channel_id);
        self.ensure_channel_conversation(&history_id, channel_title)
            .await?;
        let sent = self
            .remote
            .send_channel_file_message(
                team_id.clone(),
                channel_id.clone(),
                body.to_string(),
                mentions,
                is_important,
                is_urgent,
                path,
                name,
                current_user_id,
            )
            .await?;
        self.database
            .save_graph_messages(vec![as_local_message(sent.clone(), &history_id)])
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph publicou a mensagem, mas o histórico local não foi atualizado. Atualize o canal antes de tentar enviar novamente.",
                )
            })?;
        self.database
            .update_conversation_preview(history_id, sent.body.clone(), sent.created_at.clone())
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_cache_update_failed",
                    "O Graph publicou a mensagem, mas o histórico local não foi atualizado. Atualize o canal antes de tentar enviar novamente.",
                )
            })?;
        Ok(sent)
    }

    async fn ensure_channel_conversation(
        &self,
        history_id: &str,
        title: String,
    ) -> Result<(), AppError> {
        self.database
            .save_channel_conversations(vec![Conversation {
                id: history_id.to_string(),
                title,
                preview: String::new(),
                last_message_at: None,
                effective_activity_at: None,
                catalog_order: None,
                is_active_meeting: None,
                chat_type: "channel".to_string(),
                is_unread: None,
                avatar_members: Vec::new(),
                has_custom_avatar: false,
                avatar_photo_ref: None,
                activity_moves_chat: None,
            }])
            .await
    }

    async fn validate_current_user(&self) -> Result<String, AppError> {
        let current_user_id = self.remote.current_user_id().await?;
        let cached_id = self.database.current_user_id().await?;
        if cached_id.as_deref() != Some(current_user_id.as_str()) {
            self.database.clear_account_data().await?;
            self.database
                .save_current_user_id(current_user_id.clone())
                .await?;
        }
        Ok(current_user_id)
    }
}

fn validate_channel(team_id: &str, channel_id: &str) -> Result<(), AppError> {
    validate_id(team_id, "team")?;
    validate_id(channel_id, "channel")
}

const STANDARD_CHANNEL_REACTIONS: &[&str] = &["👍", "❤️", "😂", "😮", "😢", "🙏"];

fn normalize_channel_reaction_type(reaction_type: String) -> Result<String, AppError> {
    let reaction_type = reaction_type.trim();
    if reaction_type.is_empty()
        || reaction_type.chars().count() > 32
        || reaction_type.chars().any(char::is_control)
    {
        return Err(AppError::new(
            "invalid_channel_reaction",
            "O tipo da reação é inválido.",
        ));
    }
    Ok(reaction_unicode(reaction_type).to_string())
}

fn validate_channel_reaction_action(
    reactions: &[MessageReaction],
    reaction_type: &str,
    remove: bool,
) -> Result<(), AppError> {
    let current_user_has_reaction = reactions.iter().any(|reaction| {
        reaction_unicode(&reaction.reaction_type) == reaction_type && reaction.is_mine
    });
    if remove && !current_user_has_reaction {
        return Err(AppError::new(
            "channel_reaction_not_found",
            "Você não tem essa reação nesta mensagem.",
        ));
    }
    if !remove
        && !current_user_has_reaction
        && !STANDARD_CHANNEL_REACTIONS.contains(&reaction_type)
        && !reactions
            .iter()
            .any(|reaction| reaction_unicode(&reaction.reaction_type) == reaction_type)
    {
        return Err(AppError::new(
            "unsupported_channel_reaction",
            "Escolha uma das reações disponíveis.",
        ));
    }
    Ok(())
}

fn validate_id(value: &str, kind: &str) -> Result<(), AppError> {
    if value.trim().is_empty()
        || value != value.trim()
        || value.len() > 512
        || value.chars().any(char::is_control)
    {
        return Err(AppError::new(
            "teams_request",
            format!("O identificador de {kind} é inválido."),
        ));
    }
    Ok(())
}

fn is_valid_user_principal_name(value: &str) -> bool {
    if value.is_empty() || value.len() > 256 || value != value.trim() {
        return false;
    }
    let Some((local_part, domain)) = value.split_once('@') else {
        return false;
    };
    if local_part.is_empty()
        || !local_part.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '+')
        })
    {
        return false;
    }
    let labels = domain.split('.').collect::<Vec<_>>();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-')
                && label
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_alphanumeric())
                && label
                    .chars()
                    .next_back()
                    .is_some_and(|character| character.is_ascii_alphanumeric())
        })
}

fn channel_history_id(team_id: &str, channel_id: &str) -> String {
    format!("channel:{team_id}:{channel_id}")
}

fn as_local_message(message: ChannelMessage, history_id: &str) -> Message {
    Message {
        id: message.id,
        chat_id: history_id.to_string(),
        sender_id: message.sender_id,
        sender_name: message.sender_name,
        body: message.body,
        created_at: message.created_at,
        is_mine: message.is_mine,
        delivery_state: message.delivery_state,
        is_important: message.is_important,
        is_urgent: message.is_urgent,
        reactions: message.reactions,
        content: crate::domain::message_content::MessageContent {
            attachments: message
                .attachments
                .iter()
                .filter_map(|attachment| serde_json::to_value(attachment).ok())
                .collect(),
            ..message.content
        },
        modified_at: None,
    }
}

fn channel_page(page: MessagePage, team_id: &str, channel_id: &str) -> ChannelMessagePage {
    ChannelMessagePage {
        items: page
            .items
            .into_iter()
            .map(|message| ChannelMessage {
                id: message.id,
                team_id: team_id.to_string(),
                channel_id: channel_id.to_string(),
                sender_id: message.sender_id,
                sender_name: message.sender_name,
                body: message.body,
                created_at: message.created_at,
                is_mine: message.is_mine,
                delivery_state: message.delivery_state,
                is_important: message.is_important,
                is_urgent: message.is_urgent,
                reactions: message.reactions,
                content: crate::domain::message_content::MessageContent {
                    attachments: Vec::new(),
                    ..message.content.clone()
                },
                attachments: message
                    .content
                    .attachments
                    .into_iter()
                    .filter_map(|attachment| serde_json::from_value(attachment).ok())
                    .collect(),
            })
            .collect(),
        has_more_older: page.has_more_older,
    }
}
