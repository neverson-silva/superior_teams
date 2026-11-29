use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::{
    AppState,
    domain::teams::{
        ChannelFilesPage, ChannelMention, ChannelMessage, ChannelMessagePage, ChannelReply,
        ChannelReplyPage, SharedChannelAllowedMemberPage, TeamChannel, TeamChannelPage,
        TeamChannelTab, TeamMemberPage, TeamSettings, TeamTag, TeamTagCollection,
        TeamTagMemberPage, TeamsCatalog,
    },
    errors::AppError,
    infrastructure::remote::graph::{sharepoint_file_url, teams_tab_url},
};

#[tauri::command]
pub async fn list_joined_teams(state: State<'_, AppState>) -> Result<TeamsCatalog, AppError> {
    state.teams.joined_teams().await
}

#[tauri::command]
pub async fn load_channel_reaction_image(
    team_id: String,
    channel_id: String,
    parent_message_id: Option<String>,
    message_id: String,
    hosted_id: String,
    state: State<'_, AppState>,
) -> Result<tauri::ipc::Response, AppError> {
    let bytes = state
        .teams
        .channel_hosted_image(
            team_id,
            channel_id,
            parent_message_id,
            message_id,
            hosted_id,
        )
        .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn create_team(
    name: String,
    description: String,
    first_channel_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::Team, AppError> {
    state
        .teams
        .create_team(name, description, first_channel_name)
        .await
}

#[tauri::command]
pub async fn update_team_details(
    team_id: String,
    name: String,
    description: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .teams
        .update_team_details(team_id, name, description)
        .await
}

#[tauri::command]
pub async fn set_team_archived(
    team_id: String,
    archived: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.teams.set_team_archived(team_id, archived).await
}

#[tauri::command]
pub async fn set_channel_archived(
    team_id: String,
    channel_id: String,
    archived: bool,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .teams
        .set_channel_archived(team_id, channel_id, archived)
        .await
}

#[tauri::command]
pub async fn get_team_settings(
    team_id: String,
    state: State<'_, AppState>,
) -> Result<TeamSettings, AppError> {
    state.teams.team_settings(team_id).await
}

#[tauri::command]
pub async fn update_team_settings(
    team_id: String,
    settings: TeamSettings,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.teams.update_team_settings(team_id, settings).await
}

#[tauri::command]
pub async fn list_team_channels(
    team_id: String,
    cursor: Option<String>,
    state: State<'_, AppState>,
) -> Result<TeamChannelPage, AppError> {
    state.teams.channels(team_id, cursor).await
}

#[tauri::command]
pub async fn list_pinned_channels(state: State<'_, AppState>) -> Result<Vec<String>, AppError> {
    state.teams.pinned_channel_ids().await
}

#[tauri::command]
pub async fn set_channel_pinned(
    channel_id: String,
    pinned: bool,
    state: State<'_, AppState>,
) -> Result<Vec<String>, AppError> {
    state.teams.set_channel_pinned(channel_id, pinned).await
}

#[tauri::command]
pub async fn create_team_channel(
    team_id: String,
    name: String,
    membership_type: String,
    state: State<'_, AppState>,
) -> Result<TeamChannel, AppError> {
    state
        .teams
        .create_channel(team_id, name, membership_type)
        .await
}

#[tauri::command]
pub async fn rename_team_channel(
    team_id: String,
    channel_id: String,
    name: String,
    description: String,
    state: State<'_, AppState>,
) -> Result<TeamChannel, AppError> {
    state
        .teams
        .rename_channel(team_id, channel_id, name, description)
        .await
}

#[tauri::command]
pub async fn delete_team_channel(
    team_id: String,
    channel_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.teams.delete_channel(team_id, channel_id).await
}

#[tauri::command]
pub async fn list_team_members(
    team_id: String,
    cursor: Option<String>,
    state: State<'_, AppState>,
) -> Result<TeamMemberPage, AppError> {
    state.teams.team_members(team_id, cursor).await
}

#[tauri::command]
pub async fn list_team_tags(
    team_id: String,
    state: State<'_, AppState>,
) -> Result<TeamTagCollection, AppError> {
    state.teams.team_tags(team_id).await
}

#[tauri::command]
pub async fn list_team_tag_members(
    team_id: String,
    tag_id: String,
    cursor: Option<String>,
    state: State<'_, AppState>,
) -> Result<TeamTagMemberPage, AppError> {
    state.teams.team_tag_members(team_id, tag_id, cursor).await
}

#[tauri::command]
pub async fn create_team_tag(
    team_id: String,
    display_name: String,
    member_user_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<TeamTag, AppError> {
    state
        .teams
        .create_team_tag(team_id, display_name, member_user_ids)
        .await
}

#[tauri::command]
pub async fn update_team_tag(
    team_id: String,
    tag_id: String,
    display_name: String,
    state: State<'_, AppState>,
) -> Result<TeamTag, AppError> {
    state
        .teams
        .update_team_tag(team_id, tag_id, display_name)
        .await
}

#[tauri::command]
pub async fn delete_team_tag(
    team_id: String,
    tag_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.teams.delete_team_tag(team_id, tag_id).await
}

#[tauri::command]
pub async fn remove_team_tag_member(
    team_id: String,
    tag_id: String,
    member_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .teams
        .remove_team_tag_member(team_id, tag_id, member_id)
        .await
}

#[tauri::command]
pub async fn add_team_member(
    team_id: String,
    user_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::TeamMember, AppError> {
    state.teams.add_team_member(team_id, user_id).await
}

#[tauri::command]
pub async fn invite_team_guest(
    team_id: String,
    email: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::TeamMember, AppError> {
    state.teams.invite_team_guest(team_id, email).await
}

#[tauri::command]
pub async fn promote_team_member(
    team_id: String,
    membership_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::TeamMember, AppError> {
    state
        .teams
        .promote_team_member(team_id, membership_id)
        .await
}

#[tauri::command]
pub async fn remove_team_member(
    team_id: String,
    membership_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.teams.remove_team_member(team_id, membership_id).await
}

#[tauri::command]
pub async fn list_channel_members(
    team_id: String,
    channel_id: String,
    cursor: Option<String>,
    state: State<'_, AppState>,
) -> Result<TeamMemberPage, AppError> {
    state
        .teams
        .channel_members(team_id, channel_id, cursor)
        .await
}

#[tauri::command]
pub async fn list_shared_channel_teams(
    team_id: String,
    channel_id: String,
    cursor: Option<String>,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::SharedChannelTeamPage, AppError> {
    state
        .teams
        .shared_channel_teams(team_id, channel_id, cursor)
        .await
}

#[tauri::command]
pub async fn list_shared_channel_allowed_members(
    team_id: String,
    channel_id: String,
    shared_team_id: String,
    cursor: Option<String>,
    state: State<'_, AppState>,
) -> Result<SharedChannelAllowedMemberPage, AppError> {
    state
        .teams
        .shared_channel_allowed_members(team_id, channel_id, shared_team_id, cursor)
        .await
}

#[tauri::command]
pub async fn unshare_channel_from_team(
    team_id: String,
    channel_id: String,
    shared_team_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .teams
        .unshare_channel_from_team(team_id, channel_id, shared_team_id)
        .await
}

#[tauri::command]
pub async fn add_channel_member(
    team_id: String,
    channel_id: String,
    user_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::TeamMember, AppError> {
    state
        .teams
        .add_channel_member(team_id, channel_id, user_id)
        .await
}

#[tauri::command]
pub async fn promote_channel_member(
    team_id: String,
    channel_id: String,
    membership_id: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::TeamMember, AppError> {
    state
        .teams
        .promote_channel_member(team_id, channel_id, membership_id)
        .await
}

#[tauri::command]
pub async fn remove_channel_member(
    team_id: String,
    channel_id: String,
    membership_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .teams
        .remove_channel_member(team_id, channel_id, membership_id)
        .await
}

#[tauri::command]
pub async fn get_team_avatar_photos(
    team_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
    if team_ids.len() > 16 || team_ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err()) {
        return Err(AppError::new(
            "avatar_teams",
            "Equipes inválidas para carregar fotos.",
        ));
    }
    let account = state.database.current_user_id().await?;
    let cache_keys: Vec<_> = team_ids
        .iter()
        .map(|id| format!("team-avatar:{}", id.to_ascii_lowercase()))
        .collect();
    let cached = state
        .database
        .cached_profile_photos(cache_keys.clone())
        .await?;
    let mut result = std::collections::HashMap::new();
    let mut missing = Vec::new();
    for (id, key) in team_ids.into_iter().zip(cache_keys) {
        if let Some(photo) = cached.get(&key) {
            result.insert(id, photo.clone());
        } else {
            missing.push(id);
        }
    }
    if missing.is_empty() {
        return Ok(result);
    }
    let remote = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        state.graph.team_avatar_photos(missing),
    )
    .await
    .map_err(|_| {
        AppError::new(
            "avatar_timeout",
            "As fotos das equipes demoraram a carregar.",
        )
    })??;
    if let Some(account) = account {
        state
            .database
            .save_account_profile_photos(
                account,
                remote
                    .iter()
                    .filter_map(|(id, photo)| {
                        Some((
                            format!("team-avatar:{}", id.to_ascii_lowercase()),
                            Some(photo.as_ref()?.clone()),
                        ))
                    })
                    .collect(),
            )
            .await?;
    }
    result.extend(remote);
    Ok(result)
}

#[tauri::command]
pub async fn list_channel_files(
    team_id: String,
    channel_id: String,
    drive_id: Option<String>,
    folder_id: Option<String>,
    folder_name: Option<String>,
    cursor: Option<String>,
    state: State<'_, AppState>,
) -> Result<ChannelFilesPage, AppError> {
    state
        .teams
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

#[tauri::command]
pub async fn list_channel_tabs(
    team_id: String,
    channel_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<TeamChannelTab>, AppError> {
    state.teams.channel_tabs(team_id, channel_id).await
}

#[tauri::command]
pub async fn delete_channel_tab(
    team_id: String,
    channel_id: String,
    tab_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state
        .teams
        .delete_channel_tab(team_id, channel_id, tab_id)
        .await
}

#[tauri::command]
pub async fn add_channel_website_tab(
    team_id: String,
    channel_id: String,
    display_name: String,
    website_url: String,
    state: State<'_, AppState>,
) -> Result<TeamChannelTab, AppError> {
    state
        .teams
        .add_channel_website_tab(team_id, channel_id, display_name, website_url)
        .await
}

#[tauri::command]
pub async fn upload_channel_file(
    drive_id: String,
    folder_id: String,
    path: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::ChannelFile, AppError> {
    state
        .graph
        .upload_channel_file(&drive_id, &folder_id, &path, &name)
        .await
}

#[tauri::command]
pub async fn create_channel_folder(
    drive_id: String,
    parent_folder_id: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::ChannelFile, AppError> {
    state
        .graph
        .create_channel_folder(&drive_id, &parent_folder_id, &name)
        .await
}

#[tauri::command]
pub async fn rename_channel_file(
    drive_id: String,
    item_id: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<crate::domain::teams::ChannelFile, AppError> {
    state
        .graph
        .rename_channel_file(&drive_id, &item_id, &name)
        .await
}

#[tauri::command]
pub async fn delete_channel_file(
    drive_id: String,
    item_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.graph.delete_channel_file(&drive_id, &item_id).await
}

#[tauri::command]
pub async fn open_channel_file(app: AppHandle, web_url: String) -> Result<(), AppError> {
    let url = sharepoint_file_url(&web_url).ok_or_else(|| {
        AppError::new(
            "channel_file_url",
            "O link do arquivo do canal não é válido.",
        )
    })?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|_| AppError::new("channel_file_open", "Não foi possível abrir o arquivo."))
}

#[tauri::command]
pub async fn open_external_url(app: AppHandle, url: String) -> Result<(), AppError> {
    let parsed = parse_external_url(&url)?;
    app.opener()
        .open_url(parsed.as_str(), None::<&str>)
        .map_err(|_| AppError::new("external_url_open", "Não foi possível abrir este link."))
}

fn parse_external_url(value: &str) -> Result<Url, AppError> {
    let parsed = Url::parse(value).map_err(|_| {
        AppError::new(
            "external_url_invalid",
            "Este link não é um endereço válido.",
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(AppError::new(
            "external_url_scheme",
            "Somente links HTTP ou HTTPS podem ser abertos.",
        ));
    }
    Ok(parsed)
}

#[tauri::command]
pub async fn open_channel_tab(app: AppHandle, web_url: String) -> Result<(), AppError> {
    let url = teams_tab_url(&web_url).ok_or_else(|| {
        AppError::new(
            "channel_tab_url",
            "O link da guia não é um endereço válido do Microsoft Teams.",
        )
    })?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|_| AppError::new("channel_tab_open", "Não foi possível abrir a guia."))
}

#[tauri::command]
pub async fn open_workflows_portal(app: AppHandle) -> Result<(), AppError> {
    app.opener()
        .open_url("https://make.powerautomate.com/", None::<&str>)
        .map_err(|_| AppError::new("workflows_open", "Não foi possível abrir Workflows."))
}

#[tauri::command]
pub async fn get_cached_channel_messages(
    team_id: String,
    channel_id: String,
    state: State<'_, AppState>,
) -> Result<ChannelMessagePage, AppError> {
    state
        .teams
        .cached_channel_messages(team_id, channel_id)
        .await
}

#[tauri::command]
pub async fn sync_channel_messages(
    team_id: String,
    channel_id: String,
    channel_title: String,
    state: State<'_, AppState>,
) -> Result<ChannelMessagePage, AppError> {
    state
        .teams
        .sync_channel_messages(team_id, channel_id, channel_title)
        .await
}

#[tauri::command]
pub async fn load_older_channel_messages(
    team_id: String,
    channel_id: String,
    before_created_at: String,
    before_id: String,
    state: State<'_, AppState>,
) -> Result<ChannelMessagePage, AppError> {
    state
        .teams
        .load_older_channel_messages(team_id, channel_id, before_created_at, before_id)
        .await
}

#[tauri::command]
pub async fn get_cached_channel_replies(
    team_id: String,
    channel_id: String,
    parent_message_id: String,
    state: State<'_, AppState>,
) -> Result<ChannelReplyPage, AppError> {
    state
        .teams
        .cached_channel_replies(team_id, channel_id, parent_message_id)
        .await
}

#[tauri::command]
pub async fn sync_channel_replies(
    team_id: String,
    channel_id: String,
    parent_message_id: String,
    state: State<'_, AppState>,
) -> Result<ChannelReplyPage, AppError> {
    state
        .teams
        .sync_channel_replies(team_id, channel_id, parent_message_id)
        .await
}

#[tauri::command]
pub async fn load_older_channel_replies(
    team_id: String,
    channel_id: String,
    parent_message_id: String,
    before_created_at: String,
    before_id: String,
    state: State<'_, AppState>,
) -> Result<ChannelReplyPage, AppError> {
    state
        .teams
        .load_older_channel_replies(
            team_id,
            channel_id,
            parent_message_id,
            before_created_at,
            before_id,
        )
        .await
}

#[tauri::command]
pub async fn send_channel_message(
    team_id: String,
    channel_id: String,
    channel_title: String,
    body: String,
    mentions: Vec<ChannelMention>,
    is_important: bool,
    is_urgent: bool,
    state: State<'_, AppState>,
) -> Result<ChannelMessage, AppError> {
    state
        .teams
        .send_channel_message(
            team_id,
            channel_id,
            channel_title,
            body,
            mentions,
            is_important,
            is_urgent,
        )
        .await
}

#[tauri::command]
pub async fn send_channel_file_message(
    team_id: String,
    channel_id: String,
    channel_title: String,
    body: String,
    mentions: Vec<ChannelMention>,
    is_important: bool,
    is_urgent: bool,
    path: String,
    name: String,
    state: State<'_, AppState>,
) -> Result<ChannelMessage, AppError> {
    state
        .teams
        .send_channel_file_message(
            team_id,
            channel_id,
            channel_title,
            body,
            mentions,
            is_important,
            is_urgent,
            path,
            name,
        )
        .await
}

#[tauri::command]
pub async fn send_channel_reply(
    team_id: String,
    channel_id: String,
    parent_message_id: String,
    body: String,
    mentions: Vec<ChannelMention>,
    is_important: bool,
    is_urgent: bool,
    state: State<'_, AppState>,
) -> Result<ChannelReply, AppError> {
    state
        .teams
        .send_channel_reply(
            team_id,
            channel_id,
            parent_message_id,
            body,
            mentions,
            is_important,
            is_urgent,
        )
        .await
}

#[tauri::command]
pub async fn delete_channel_message(
    team_id: String,
    channel_id: String,
    message_id: String,
    state: State<'_, AppState>,
) -> Result<ChannelMessage, AppError> {
    state
        .teams
        .delete_channel_message(team_id, channel_id, message_id)
        .await
}

#[tauri::command]
pub async fn edit_channel_message(
    team_id: String,
    channel_id: String,
    message_id: String,
    body: String,
    state: State<'_, AppState>,
) -> Result<ChannelMessage, AppError> {
    state
        .teams
        .edit_channel_message(team_id, channel_id, message_id, body)
        .await
}

#[tauri::command]
pub async fn delete_channel_reply(
    team_id: String,
    channel_id: String,
    parent_message_id: String,
    reply_id: String,
    state: State<'_, AppState>,
) -> Result<ChannelReply, AppError> {
    state
        .teams
        .delete_channel_reply(team_id, channel_id, parent_message_id, reply_id)
        .await
}

#[tauri::command]
pub async fn edit_channel_reply(
    team_id: String,
    channel_id: String,
    parent_message_id: String,
    reply_id: String,
    body: String,
    state: State<'_, AppState>,
) -> Result<ChannelReply, AppError> {
    state
        .teams
        .edit_channel_reply(team_id, channel_id, parent_message_id, reply_id, body)
        .await
}

#[tauri::command]
pub async fn change_channel_message_reaction(
    team_id: String,
    channel_id: String,
    message_id: String,
    reaction_type: String,
    remove: bool,
    state: State<'_, AppState>,
) -> Result<ChannelMessage, AppError> {
    state
        .teams
        .change_channel_message_reaction(team_id, channel_id, message_id, reaction_type, remove)
        .await
}

#[tauri::command]
pub async fn change_channel_reply_reaction(
    team_id: String,
    channel_id: String,
    parent_message_id: String,
    reply_id: String,
    reaction_type: String,
    remove: bool,
    state: State<'_, AppState>,
) -> Result<ChannelReply, AppError> {
    state
        .teams
        .change_channel_reply_reaction(
            team_id,
            channel_id,
            parent_message_id,
            reply_id,
            reaction_type,
            remove,
        )
        .await
}

#[cfg(test)]
mod external_url_tests {
    use super::*;

    #[test]
    fn external_url_policy_accepts_web_urls_and_rejects_active_or_credential_urls() {
        assert!(parse_external_url("https://example.com/path?q=one").is_ok());
        assert!(parse_external_url("http://example.com").is_ok());
        assert!(parse_external_url("javascript:alert(1)").is_err());
        assert!(parse_external_url("file:///etc/passwd").is_err());
        assert!(parse_external_url("https://user:secret@example.com").is_err());
        assert!(parse_external_url("https://[invalid").is_err());
    }
}
