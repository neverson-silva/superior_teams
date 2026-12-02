use chatsvc::{Error as ChatSvcError, Pins};
use serde::Deserialize;
use serde_json::json;
use session::{Method, Request};
use std::{collections::HashSet, time::Duration};
use url::Url;

use super::files::ChannelFileReference;
use super::{
    GRAPH_ROOT, GraphClient, GraphMessage, ODataPage, WEBSITE_TAB_APP_ID,
    aggregate_channel_reactions, graph_url, validate_graph_url,
};
use crate::{
    application::teams_remote::{
        RemoteChannelMessagePage, RemoteChannelReplyPage, TeamsRemote, TeamsRemoteFuture,
    },
    domain::teams::{
        ChannelFile, ChannelFilesPage, ChannelMention, ChannelMessage, ChannelMessageAttachment,
        ChannelReply, SharedChannelAllowedMember, SharedChannelAllowedMemberPage,
        SharedChannelTeam, SharedChannelTeamPage, Team, TeamChannel, TeamChannelPage,
        TeamChannelTab, TeamMember, TeamMemberPage, TeamSettings, TeamTag, TeamTagCollection,
        TeamTagMember, TeamTagMemberPage, TeamsCatalog,
    },
    errors::AppError,
    infrastructure::security::auth_service::map_session_error,
};

const CHANNEL_PAGE_SIZE: &str = "50";
const CHANNEL_FILES_PAGE_SIZE: &str = "50";
const CHANNEL_TAB_PAGE_LIMIT: usize = 20;
const TEAM_PAGE_LIMIT: usize = 10;
const TEAM_RESULT_LIMIT: usize = 501;
const TEAM_OPERATION_POLL_INTERVAL: Duration = Duration::from_secs(31);
const TEAM_OPERATION_MAX_POLLS: usize = 12;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamsAsyncOperation {
    operation_type: Option<String>,
    status: String,
    target_resource_id: Option<String>,
    target_resource_location: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChannelTab {
    id: String,
    display_name: String,
    web_url: Option<String>,
    teams_app: Option<GraphChannelTabApp>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChannelTabApp {
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamInstalledApp {
    teams_app_definition: Option<GraphTeamAppDefinition>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamAppDefinition {
    teams_app_id: Option<String>,
}

struct CompletedTeamsOperation {
    team_id: String,
    operation: GraphTeamsAsyncOperation,
}

pub fn sharepoint_file_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let trusted_host = [
        "sharepoint.com",
        "sharepoint.us",
        "sharepoint.cn",
        "sharepoint.de",
        "sharepoint-mil.us",
        "sharepoint-df.com",
        "1drv.ms",
    ]
    .iter()
    .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && trusted_host)
        .then_some(url)
}

pub fn teams_tab_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let path = url.path_segments()?.collect::<Vec<_>>();
    let valid_tab_path =
        path.len() >= 3 && path[0] == "l" && matches!(path[1], "channel" | "entity");
    (url.scheme() == "https"
        && url.host_str()?.eq_ignore_ascii_case("teams.microsoft.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && valid_tab_path)
        .then_some(url)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeam {
    id: String,
    display_name: String,
    description: Option<String>,
    is_archived: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamSettings {
    member_settings: Option<GraphTeamMemberSettings>,
    messaging_settings: Option<GraphTeamMessagingSettings>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamMemberSettings {
    allow_create_update_channels: Option<bool>,
    allow_create_private_channels: Option<bool>,
    allow_delete_channels: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamMessagingSettings {
    allow_user_edit_messages: Option<bool>,
    allow_user_delete_messages: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphChannel {
    id: String,
    display_name: String,
    description: Option<String>,
    membership_type: Option<String>,
    is_archived: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamMember {
    id: String,
    user_id: Option<String>,
    display_name: Option<String>,
    email: Option<String>,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(rename = "@microsoft.graph.originalSourceMembershipUrl")]
    original_source_membership_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamworkTag {
    id: String,
    team_id: Option<String>,
    display_name: String,
    description: Option<String>,
    member_count: Option<usize>,
    tag_type: Option<String>,
}

impl GraphTeamworkTag {
    fn into_domain(self) -> TeamTag {
        TeamTag {
            id: self.id,
            display_name: self.display_name,
            description: self.description,
            member_count: self.member_count,
            tag_type: self.tag_type,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamworkTagMember {
    id: String,
    user_id: String,
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphSharedChannelTeam {
    id: String,
    display_name: Option<String>,
    tenant_id: Option<String>,
    is_host_team: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphSharedChannelAllowedMember {
    id: String,
    user_id: Option<String>,
    display_name: Option<String>,
    email: Option<String>,
    tenant_id: Option<String>,
    roles: Option<Vec<String>>,
}

async fn wait_for_team_operation(
    client: &GraphClient,
    location: &str,
    expected_team_id: Option<&str>,
    expected_type: &str,
    scope: &str,
) -> Result<CompletedTeamsOperation, AppError> {
    let operation_url = graph_location_url(location).map_err(|_| {
        AppError::new(
            "teams_operation",
            "O Graph retornou um endereço de operação inválido.",
        )
    })?;

    let (team_id, operation_id) =
        parse_teams_operation_path(operation_url.path()).ok_or_else(|| {
            AppError::new(
                "teams_operation",
                "O Graph retornou um endereço de operação fora da rota documentada.",
            )
        })?;
    if uuid::Uuid::parse_str(&team_id).is_err()
        || uuid::Uuid::parse_str(&operation_id).is_err()
        || expected_team_id.is_some_and(|expected| !expected.eq_ignore_ascii_case(&team_id))
        || operation_url.query().is_some()
        || operation_url.fragment().is_some()
    {
        return Err(AppError::new(
            "teams_operation",
            "O Graph retornou uma operação que não corresponde à equipe ou canal selecionado.",
        ));
    }

    for _ in 0..TEAM_OPERATION_MAX_POLLS {
        tokio::time::sleep(TEAM_OPERATION_POLL_INTERVAL).await;
        let mut request = Request::get(operation_url.to_string());
        request.headers.push((
            "Prefer".to_string(),
            "include-unknown-enum-members".to_string(),
        ));
        let operation: GraphTeamsAsyncOperation = client.request_json(request, scope).await?;
        if operation.operation_type.as_deref() != Some(expected_type) {
            return Err(AppError::new(
                "teams_operation",
                "O Graph retornou um tipo de operação inesperado.",
            ));
        }
        match operation.status.as_str() {
            "succeeded" => {
                return Ok(CompletedTeamsOperation { team_id, operation });
            }
            "failed" => {
                return Err(AppError::new(
                    "teams_operation_failed",
                    "O Graph não conseguiu concluir a operação para esta equipe.",
                ));
            }
            "notStarted" | "inProgress" => {}
            _ => {
                return Err(AppError::new(
                    "teams_operation",
                    "O Graph retornou um status de operação desconhecido.",
                ));
            }
        }
    }
    Err(AppError::new(
        "teams_operation_timeout",
        "O Graph ainda não confirmou a operação. Atualize os dados antes de tentar novamente.",
    ))
}

fn graph_location_url(value: &str) -> Result<Url, AppError> {
    let url = if value.starts_with("https://") || value.starts_with("http://") {
        Url::parse(value).map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
    } else {
        let path = value.trim_start_matches('/');
        Url::parse(&format!("{GRAPH_ROOT}/{path}"))
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?
    };
    validate_graph_url(url.as_str())?;
    Ok(url)
}

fn parse_teams_operation_path(path: &str) -> Option<(String, String)> {
    if let Some(route) = path.strip_prefix("/v1.0/teams/") {
        if let Some((team_id, operation_id)) = route.split_once("/operations/") {
            if !team_id.is_empty()
                && !team_id.contains('/')
                && !operation_id.is_empty()
                && !operation_id.contains('/')
            {
                return Some((team_id.to_string(), operation_id.to_string()));
            }
            return None;
        }
    }

    let route = path.strip_prefix("/v1.0/teams(")?;
    let (team_token, operation_token) = route.split_once(")/operations(")?;
    let operation_token = operation_token.strip_suffix(')')?;
    let team_id = team_token
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
        .unwrap_or(team_token);
    let operation_id = operation_token
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
        .unwrap_or(operation_token);
    if team_id.is_empty()
        || operation_id.is_empty()
        || team_id.contains(['(', ')', '/', '\''])
        || operation_id.contains(['(', ')', '/', '\''])
    {
        return None;
    }
    Some((team_id.to_string(), operation_id.to_string()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphDriveItem {
    id: String,
    name: String,
    web_url: Option<String>,
    size: Option<u64>,
    last_modified_date_time: Option<String>,
    file: Option<GraphDriveFileFacet>,
    folder: Option<GraphDriveFolderFacet>,
    parent_reference: Option<GraphDriveParentReference>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphDriveFileFacet {
    mime_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphDriveFolderFacet {
    child_count: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphDriveParentReference {
    drive_id: Option<String>,
}

impl TeamsRemote for GraphClient {
    fn current_user_id(&self) -> TeamsRemoteFuture<'_, String> {
        Box::pin(async move { Ok(self.get_current_user().await?.id) })
    }

    fn joined_teams(&self) -> TeamsRemoteFuture<'_, TeamsCatalog> {
        Box::pin(async move {
            let mut next = Some(graph_url(&["me", "joinedTeams"])?);
            let mut teams = Vec::new();
            let mut truncated = false;
            for _ in 0..TEAM_PAGE_LIMIT {
                let Some(url) = next.take() else { break };
                validate_collection_cursor(&url, &["me", "joinedTeams"])?;
                let page: ODataPage<GraphTeam> = self.get_json(&url, "Team.ReadBasic.All").await?;
                let remaining = TEAM_RESULT_LIMIT.saturating_sub(teams.len());
                teams.extend(page.value.into_iter().take(remaining).map(|team| Team {
                    id: team.id,
                    display_name: team.display_name,
                    description: team.description,
                    is_archived: team.is_archived.unwrap_or(false),
                }));
                next = page.next_link;
                if teams.len() >= TEAM_RESULT_LIMIT {
                    truncated = true;
                    break;
                }
            }
            if next.is_some() {
                truncated = true;
            }
            Ok(TeamsCatalog {
                items: teams,
                truncated,
            })
        })
    }

    fn create_team(
        &self,
        display_name: String,
        description: String,
        first_channel_name: Option<String>,
    ) -> TeamsRemoteFuture<'_, Team> {
        Box::pin(async move {
            let mut payload = json!({
                "template@odata.bind": format!("{GRAPH_ROOT}/teamsTemplates('standard')"),
                "displayName": display_name,
            });
            if !description.is_empty() {
                payload["description"] = json!(description);
            }
            if let Some(first_channel_name) = first_channel_name {
                payload["firstChannelName"] = json!(first_channel_name);
            }
            let mut request = Request::with_body(Method::Post, graph_url(&["teams"])?, payload);
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "Team.Create").await?;
            if response.status != 202 {
                return Err(AppError::new(
                    "team_create",
                    "O Graph não iniciou a criação da equipe.",
                ));
            }
            let location = response
                .body
                .get("location")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    AppError::new(
                        "team_create_operation",
                        "O Graph iniciou a criação, mas não retornou o endereço para acompanhar o status.",
                    )
                })?;
            let completed =
                wait_for_team_operation(self, location, None, "createTeam", "Team.Create").await?;
            let team_id = completed
                .operation
                .target_resource_id
                .filter(|id| uuid::Uuid::parse_str(id).is_ok())
                .ok_or_else(|| {
                    AppError::new(
                        "team_create_operation",
                        "O Graph concluiu a operação, mas não retornou um identificador de equipe válido.",
                    )
                })?;
            if !team_id.eq_ignore_ascii_case(&completed.team_id) {
                return Err(AppError::new(
                    "team_create_operation",
                    "A operação Graph foi concluída para uma equipe diferente da solicitada.",
                ));
            }
            Ok(Team {
                id: team_id,
                display_name,
                description: (!description.is_empty()).then_some(description),
                is_archived: false,
            })
        })
    }

    fn update_team_details(
        &self,
        team_id: String,
        display_name: String,
        description: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&["groups", &team_id])?;
            let mut request = Request::with_body(
                Method::Patch,
                url,
                serde_json::json!({ "displayName": display_name, "description": description }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "Group.ReadWrite.All").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "team_update",
                    "O Graph não confirmou a atualização dos dados da equipe.",
                ));
            }
            Ok(())
        })
    }

    fn set_team_archived(&self, team_id: String, archived: bool) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let action = if archived { "archive" } else { "unarchive" };
            let url = graph_url(&["teams", &team_id, action])?;
            let mut request = Request::get(url);
            request.method = Method::Post;
            let response = self.request(request, "TeamSettings.ReadWrite.All").await?;
            if response.status != 202 {
                return Err(AppError::new(
                    "team_archive",
                    "O Graph não iniciou a operação de arquivamento da equipe.",
                ));
            }
            let location = response
                .body
                .get("location")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    AppError::new(
                        "team_archive_operation",
                        "O Graph iniciou a operação, mas não retornou o endereço para acompanhar o status.",
                    )
                })?;
            let expected_type = if archived {
                "archiveTeam"
            } else {
                "unarchiveTeam"
            };
            wait_for_team_operation(
                self,
                location,
                Some(&team_id),
                expected_type,
                "TeamSettings.ReadWrite.All",
            )
            .await?;
            Ok(())
        })
    }

    fn team_settings(&self, team_id: String) -> TeamsRemoteFuture<'_, TeamSettings> {
        Box::pin(async move {
            let mut url = Url::parse(&graph_url(&["teams", &team_id])?)
                .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
            url.query_pairs_mut()
                .append_pair("$select", "memberSettings,messagingSettings");
            let settings: GraphTeamSettings =
                self.get_json(url.as_str(), "TeamSettings.Read.All").await?;
            let member = settings.member_settings.ok_or_else(|| {
                AppError::new(
                    "team_settings",
                    "O Graph não retornou as configurações de membros.",
                )
            })?;
            let messaging = settings.messaging_settings.ok_or_else(|| {
                AppError::new(
                    "team_settings",
                    "O Graph não retornou as configurações de mensagens.",
                )
            })?;
            Ok(TeamSettings {
                allow_create_update_channels: member.allow_create_update_channels.ok_or_else(
                    || {
                        AppError::new(
                            "team_settings",
                            "O Graph não retornou a permissão para editar canais.",
                        )
                    },
                )?,
                allow_create_private_channels: member.allow_create_private_channels.ok_or_else(
                    || {
                        AppError::new(
                            "team_settings",
                            "O Graph não retornou a permissão para canais privados.",
                        )
                    },
                )?,
                allow_delete_channels: member.allow_delete_channels.ok_or_else(|| {
                    AppError::new(
                        "team_settings",
                        "O Graph não retornou a permissão para excluir canais.",
                    )
                })?,
                allow_user_edit_messages: messaging.allow_user_edit_messages.ok_or_else(|| {
                    AppError::new(
                        "team_settings",
                        "O Graph não retornou a permissão para editar mensagens.",
                    )
                })?,
                allow_user_delete_messages: messaging.allow_user_delete_messages.ok_or_else(
                    || {
                        AppError::new(
                            "team_settings",
                            "O Graph não retornou a permissão para excluir mensagens.",
                        )
                    },
                )?,
            })
        })
    }

    fn update_team_settings(
        &self,
        team_id: String,
        settings: TeamSettings,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id])?;
            let mut request = Request::with_body(
                Method::Patch,
                url,
                serde_json::json!({
                    "memberSettings": {
                        "allowCreateUpdateChannels": settings.allow_create_update_channels,
                        "allowCreatePrivateChannels": settings.allow_create_private_channels,
                        "allowDeleteChannels": settings.allow_delete_channels
                    },
                    "messagingSettings": {
                        "allowUserEditMessages": settings.allow_user_edit_messages,
                        "allowUserDeleteMessages": settings.allow_user_delete_messages
                    }
                }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "TeamSettings.ReadWrite.All").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "team_settings_update",
                    "O Graph não confirmou a atualização das configurações.",
                ));
            }
            Ok(())
        })
    }

    fn team_members(
        &self,
        team_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamMemberPage> {
        Box::pin(async move {
            let resource = ["teams", &team_id, "members"];
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &resource)?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&resource)?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut()
                        .append_pair("$top", "50")
                        .append_pair("$select", "id,userId,displayName,email,roles");
                    url.to_string()
                }
            };
            let page: ODataPage<GraphTeamMember> =
                self.get_json(&url, "TeamMember.Read.All").await?;
            Ok(TeamMemberPage {
                items: page
                    .value
                    .into_iter()
                    .map(|member| TeamMember {
                        membership_id: member.id,
                        user_id: member.user_id,
                        display_name: member
                            .display_name
                            .or_else(|| member.email.clone())
                            .unwrap_or_else(|| "Membro sem nome".to_string()),
                        email: member.email,
                        roles: member.roles,
                        is_indirect: member.original_source_membership_url.is_some(),
                    })
                    .collect(),
                next_cursor: page.next_link,
            })
        })
    }

    fn team_tags(&self, team_id: String) -> TeamsRemoteFuture<'_, TeamTagCollection> {
        Box::pin(async move {
            let resource = ["teams", &team_id, "tags"];
            let mut next = Some({
                let mut url = Url::parse(&graph_url(&resource)?)
                    .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                url.query_pairs_mut().append_pair("$top", "200");
                url.to_string()
            });
            let mut tags = Vec::new();
            let mut truncated = false;
            for _ in 0..5 {
                let Some(url) = next.take() else { break };
                validate_collection_cursor(&url, &resource)?;
                let page: ODataPage<GraphTeamworkTag> =
                    self.get_json(&url, "TeamworkTag.Read").await?;
                let remaining = 201usize.saturating_sub(tags.len());
                tags.extend(
                    page.value
                        .into_iter()
                        .take(remaining)
                        .map(|tag| tag.into_domain()),
                );
                next = page.next_link;
                if tags.len() >= 201 {
                    truncated = true;
                    break;
                }
            }
            if next.is_some() {
                truncated = true;
            }
            tags.truncate(200);
            Ok(TeamTagCollection {
                items: tags,
                truncated,
            })
        })
    }

    fn team_tag_members(
        &self,
        team_id: String,
        tag_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamTagMemberPage> {
        Box::pin(async move {
            let resource = ["teams", &team_id, "tags", &tag_id, "members"];
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &resource)?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&resource)?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut()
                        .append_pair("$top", "50")
                        .append_pair("$select", "id,userId,displayName");
                    url.to_string()
                }
            };
            let page: ODataPage<GraphTeamworkTagMember> =
                self.get_json(&url, "TeamworkTag.Read").await?;
            Ok(TeamTagMemberPage {
                items: page
                    .value
                    .into_iter()
                    .take(50)
                    .map(|member| TeamTagMember {
                        id: member.id,
                        user_id: member.user_id,
                        display_name: member.display_name,
                    })
                    .collect(),
                next_cursor: page.next_link,
            })
        })
    }

    fn create_team_tag(
        &self,
        team_id: String,
        display_name: String,
        member_user_ids: Vec<String>,
    ) -> TeamsRemoteFuture<'_, TeamTag> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "tags"])?;
            let mut request = Request::with_body(
                Method::Post,
                url,
                json!({
                    "displayName": display_name,
                    "members": member_user_ids.into_iter().map(|user_id| json!({"userId": user_id})).collect::<Vec<_>>(),
                }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "TeamworkTag.ReadWrite").await?;
            if response.status != 201 {
                return Err(AppError::new(
                    "team_tag_create",
                    "O Graph não confirmou a criação da tag da equipe.",
                ));
            }
            let tag: GraphTeamworkTag = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "graph_response",
                    "O Graph retornou uma tag de equipe incompleta.",
                )
            })?;
            if tag.team_id.as_deref().is_some_and(|value| value != team_id)
                || tag.display_name != display_name
            {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph retornou uma tag diferente da solicitada.",
                ));
            }
            Ok(tag.into_domain())
        })
    }

    fn update_team_tag(
        &self,
        team_id: String,
        tag_id: String,
        display_name: String,
    ) -> TeamsRemoteFuture<'_, TeamTag> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "tags", &tag_id])?;
            let mut request =
                Request::with_body(Method::Patch, url, json!({"displayName": display_name}));
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "TeamworkTag.ReadWrite").await?;
            if response.status != 200 {
                return Err(AppError::new(
                    "team_tag_update",
                    "O Graph não confirmou a renomeação da tag.",
                ));
            }
            let tag: GraphTeamworkTag = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "graph_response",
                    "O Graph retornou uma tag atualizada incompleta.",
                )
            })?;
            if tag.id != tag_id || tag.display_name != display_name {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph não confirmou a tag solicitada.",
                ));
            }
            Ok(tag.into_domain())
        })
    }

    fn delete_team_tag(&self, team_id: String, tag_id: String) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "tags", &tag_id])?;
            let mut request = Request::get(url);
            request.method = Method::Delete;
            let response = self.request(request, "TeamworkTag.ReadWrite").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "team_tag_delete",
                    "O Graph não confirmou a exclusão da tag.",
                ));
            }
            Ok(())
        })
    }

    fn remove_team_tag_member(
        &self,
        team_id: String,
        tag_id: String,
        member_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "tags", &tag_id, "members", &member_id])?;
            let mut request = Request::get(url);
            request.method = Method::Delete;
            let response = self.request(request, "TeamworkTag.ReadWrite").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "team_tag_member_remove",
                    "O Graph não confirmou a remoção da pessoa da tag.",
                ));
            }
            Ok(())
        })
    }

    fn get_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "members", &membership_id])?;
            let member: GraphTeamMember = self.get_json(&url, "TeamMember.Read.All").await?;
            Ok(team_member_into_domain(member))
        })
    }

    fn add_team_member(
        &self,
        team_id: String,
        user_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember> {
        Box::pin(async move {
            let mut request = Request::get(graph_url(&["teams", &team_id, "members"])?);
            request.method = Method::Post;
            request.body = Some(json!({
                "@odata.type": "#microsoft.graph.aadUserConversationMember",
                "user@odata.bind": format!("https://graph.microsoft.com/v1.0/users('{user_id}')"),
            }));
            let response = self
                .request(request, "TeamMember.ReadWriteNonOwnerRole.All")
                .await?;
            if response.status != 201 {
                return Err(AppError::new(
                    "graph_response",
                    "O Microsoft Graph não confirmou a inclusão do membro.",
                ));
            }
            let member: GraphTeamMember = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "graph_response",
                    "A equipe recebeu o membro, mas a resposta veio incompleta. Atualize a lista.",
                )
            })?;
            Ok(team_member_into_domain(member))
        })
    }

    fn invite_guest_to_organization(&self, email: String) -> TeamsRemoteFuture<'_, String> {
        Box::pin(async move {
            let mut request = Request::get(graph_url(&["invitations"])?);
            request.method = Method::Post;
            request.body = Some(json!({
                "invitedUserEmailAddress": email.clone(),
                "inviteRedirectUrl": "https://teams.microsoft.com",
                "sendInvitationMessage": true,
            }));
            let response = self.request(request, "User.Invite.All").await?;
            if response.status != 201 {
                return Err(AppError::new(
                    "team_guest_invitation",
                    "O Microsoft Graph não confirmou o convite externo.",
                ));
            }
            let invited_email = response
                .body
                .get("invitedUserEmailAddress")
                .and_then(serde_json::Value::as_str);
            let invited_user_type = response
                .body
                .get("invitedUserType")
                .and_then(serde_json::Value::as_str);
            if invited_user_type != Some("Guest")
                || !invited_email.is_some_and(|value| value.eq_ignore_ascii_case(&email))
            {
                return Err(AppError::new(
                    "team_guest_invited",
                    "O Graph criou um convite, mas a resposta não confirmou a conta convidada solicitada; ela ainda não foi adicionada à equipe.",
                ));
            }
            let user_id = response
                .body
                .get("invitedUser")
                .and_then(|user| user.get("id"))
                .and_then(serde_json::Value::as_str)
                .filter(|id| uuid::Uuid::parse_str(id).is_ok())
                .map(str::to_owned)
                .ok_or_else(|| {
                    AppError::new(
                        "team_guest_invited",
                        "O Graph enviou o convite, mas não retornou um identificador válido; o convidado ainda não foi adicionado à equipe.",
                    )
                })?;
            Ok(user_id)
        })
    }

    fn promote_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "members", &membership_id])?;
            let request = Request::with_body(
                Method::Patch,
                url,
                json!({
                    "@odata.type": "#microsoft.graph.aadUserConversationMember",
                    "roles": ["owner"]
                }),
            );
            let response = self.request(request, "TeamMember.ReadWrite.All").await?;
            if response.status != 200 {
                return Err(AppError::new(
                    "team_member_role_update",
                    "O Graph não confirmou a promoção do membro.",
                ));
            }
            let member: GraphTeamMember = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "team_member_role_update",
                    "O Graph confirmou a alteração, mas retornou dados incompletos.",
                )
            })?;
            Ok(team_member_into_domain(member))
        })
    }

    fn team_member_exists(&self, team_id: String, user_id: String) -> TeamsRemoteFuture<'_, bool> {
        Box::pin(async move {
            let mut url = Url::parse(&graph_url(&["teams", &team_id, "members"])?)
                .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
            url.query_pairs_mut()
                .append_pair(
                    "$filter",
                    &format!("microsoft.graph.aadUserConversationMember/userId eq '{user_id}'"),
                )
                .append_pair("$select", "id")
                .append_pair("$top", "1");
            let page: ODataPage<GraphTeamMember> =
                self.get_json(url.as_str(), "TeamMember.Read.All").await?;
            Ok(!page.value.is_empty())
        })
    }

    fn remove_team_member(
        &self,
        team_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let mut request =
                Request::get(graph_url(&["teams", &team_id, "members", &membership_id])?);
            request.method = Method::Delete;
            let response = self
                .request(request, "TeamMember.ReadWriteNonOwnerRole.All")
                .await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "graph_response",
                    "O Microsoft Graph não confirmou a remoção do membro.",
                ));
            }
            Ok(())
        })
    }

    fn channel_members(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamMemberPage> {
        Box::pin(async move {
            let resource = ["teams", &team_id, "channels", &channel_id, "allMembers"];
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &resource)?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&resource)?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut()
                        .append_pair("$select", "id,userId,displayName,email,roles");
                    url.to_string()
                }
            };
            let page: ODataPage<GraphTeamMember> =
                self.get_json(&url, "ChannelMember.Read.All").await?;
            Ok(TeamMemberPage {
                items: page
                    .value
                    .into_iter()
                    .map(team_member_into_domain)
                    .collect(),
                next_cursor: page.next_link,
            })
        })
    }

    fn shared_channel_teams(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, SharedChannelTeamPage> {
        Box::pin(async move {
            let resource = [
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "sharedWithTeams",
            ];
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &resource)?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&resource)?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut()
                        .append_pair("$select", "id,displayName,tenantId,isHostTeam");
                    url.to_string()
                }
            };
            let page: ODataPage<GraphSharedChannelTeam> =
                self.get_json(&url, "ChannelMember.Read.All").await?;
            Ok(SharedChannelTeamPage {
                items: page
                    .value
                    .into_iter()
                    .map(|team| SharedChannelTeam {
                        id: team.id,
                        display_name: team.display_name,
                        tenant_id: team.tenant_id,
                        is_host_team: team.is_host_team,
                    })
                    .collect(),
                next_cursor: page.next_link,
            })
        })
    }

    fn shared_channel_allowed_members(
        &self,
        team_id: String,
        channel_id: String,
        shared_team_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, SharedChannelAllowedMemberPage> {
        Box::pin(async move {
            let resource = [
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "sharedWithTeams",
                &shared_team_id,
                "allowedMembers",
            ];
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &resource)?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&resource)?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut()
                        .append_pair("$select", "id,userId,displayName,email,tenantId,roles");
                    url.to_string()
                }
            };
            let page: ODataPage<GraphSharedChannelAllowedMember> =
                self.get_json(&url, "ChannelMember.Read.All").await?;
            Ok(SharedChannelAllowedMemberPage {
                items: page
                    .value
                    .into_iter()
                    .map(|member| SharedChannelAllowedMember {
                        membership_id: member.id,
                        user_id: member.user_id,
                        display_name: member.display_name,
                        email: member.email,
                        tenant_id: member.tenant_id,
                        roles: member.roles.unwrap_or_default(),
                    })
                    .collect(),
                next_cursor: page.next_link,
            })
        })
    }

    fn unshare_channel_from_team(
        &self,
        team_id: String,
        channel_id: String,
        shared_team_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "sharedWithTeams",
                &shared_team_id,
            ])?;
            let association: GraphSharedChannelTeam =
                self.get_json(&url, "ChannelMember.Read.All").await?;
            if association.id != shared_team_id || association.is_host_team {
                return Err(AppError::new(
                    "channel_shared_team_host",
                    "O vínculo anfitrião do canal não pode ser removido por esta ação.",
                ));
            }
            let mut request = Request::get(url);
            request.method = Method::Delete;
            let response = self.request(request, "ChannelMember.ReadWrite.All").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "channel_unshare",
                    "O Graph não confirmou a remoção do vínculo com esta equipe.",
                ));
            }
            Ok(())
        })
    }

    fn channel_membership_type(
        &self,
        team_id: String,
        channel_id: String,
    ) -> TeamsRemoteFuture<'_, String> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "channels", &channel_id])?;
            let mut request = Request::get(url);
            request.headers.push((
                "Prefer".to_string(),
                "include-unknown-enum-members".to_string(),
            ));
            let channel: GraphChannel = self.request_json(request, "Channel.ReadBasic.All").await?;
            channel.membership_type.ok_or_else(|| {
                AppError::new(
                    "channel_membership_type",
                    "O Graph não informou o tipo deste canal.",
                )
            })
        })
    }

    fn set_channel_archived(
        &self,
        team_id: String,
        channel_id: String,
        archived: bool,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let action = if archived { "archive" } else { "unarchive" };
            let url = graph_url(&["teams", &team_id, "channels", &channel_id, action])?;
            let mut request = Request::get(url);
            request.method = Method::Post;
            let response = self
                .request(request, "ChannelSettings.ReadWrite.All")
                .await?;
            if response.status != 202 {
                return Err(AppError::new(
                    "channel_archive",
                    "O Graph não iniciou a operação de arquivamento do canal.",
                ));
            }
            let location = response
                .body
                .get("location")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    AppError::new(
                        "channel_archive_operation",
                        "O Graph iniciou a operação, mas não retornou o endereço para acompanhar o status.",
                    )
                })?;
            let expected_type = if archived {
                "archiveChannel"
            } else {
                "unarchiveChannel"
            };
            wait_for_team_operation(
                self,
                location,
                Some(&team_id),
                expected_type,
                "ChannelSettings.ReadWrite.All",
            )
            .await?;
            Ok(())
        })
    }

    fn get_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember> {
        Box::pin(async move {
            let url = graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "members",
                &membership_id,
            ])?;
            let member: GraphTeamMember = self.get_json(&url, "ChannelMember.Read.All").await?;
            Ok(team_member_into_domain(member))
        })
    }

    fn promote_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember> {
        Box::pin(async move {
            let url = graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "members",
                &membership_id,
            ])?;
            let request = Request::with_body(
                Method::Patch,
                url,
                serde_json::json!({
                    "@odata.type": "#microsoft.graph.aadUserConversationMember",
                    "roles": ["owner"]
                }),
            );
            let response = self.request(request, "ChannelMember.ReadWrite.All").await?;
            if response.status != 200 {
                return Err(AppError::new(
                    "channel_member_role_update",
                    "O Graph não confirmou a promoção do membro.",
                ));
            }
            let member: GraphTeamMember = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "channel_member_role_update",
                    "O Graph confirmou a alteração, mas retornou dados incompletos.",
                )
            })?;
            if member.id != membership_id
                || !member
                    .roles
                    .iter()
                    .any(|role| role.eq_ignore_ascii_case("owner"))
            {
                return Err(AppError::new(
                    "channel_member_role_update",
                    "O Graph confirmou a atualização, mas não retornou o papel de proprietário esperado.",
                ));
            }
            Ok(team_member_into_domain(member))
        })
    }

    fn add_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        user_id: String,
    ) -> TeamsRemoteFuture<'_, TeamMember> {
        Box::pin(async move {
            let mut request = Request::get(graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "members",
            ])?);
            request.method = Method::Post;
            request.body = Some(json!({
                "@odata.type": "#microsoft.graph.aadUserConversationMember",
                "roles": [],
                "user@odata.bind": format!("https://graph.microsoft.com/v1.0/users('{user_id}')"),
            }));
            let response = self.request(request, "ChannelMember.ReadWrite.All").await?;
            if response.status != 201 {
                return Err(AppError::new(
                    "graph_response",
                    "O Microsoft Graph não confirmou a inclusão do membro no canal.",
                ));
            }
            let member: GraphTeamMember = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "graph_response",
                    "O canal recebeu o membro, mas a resposta veio incompleta. Atualize a lista.",
                )
            })?;
            Ok(team_member_into_domain(member))
        })
    }

    fn channel_member_has_access(
        &self,
        team_id: String,
        channel_id: String,
        user_id: String,
    ) -> TeamsRemoteFuture<'_, bool> {
        Box::pin(async move {
            let mut url = Url::parse(&graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "allMembers",
            ])?)
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
            url.query_pairs_mut()
                .append_pair(
                    "$filter",
                    &format!("microsoft.graph.aadUserConversationMember/userId eq '{user_id}'"),
                )
                .append_pair("$select", "id,userId");
            let page: ODataPage<GraphTeamMember> = self
                .get_json(url.as_str(), "ChannelMember.Read.All")
                .await?;
            Ok(!page.value.is_empty())
        })
    }

    fn remove_channel_member(
        &self,
        team_id: String,
        channel_id: String,
        membership_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let mut request = Request::get(graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "members",
                &membership_id,
            ])?);
            request.method = Method::Delete;
            let response = self.request(request, "ChannelMember.ReadWrite.All").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "graph_response",
                    "O Microsoft Graph não confirmou a remoção do membro do canal.",
                ));
            }
            Ok(())
        })
    }

    fn channels(
        &self,
        team_id: String,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, TeamChannelPage> {
        Box::pin(async move {
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &["teams", &team_id, "channels"])?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&["teams", &team_id, "channels"])?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut().append_pair(
                        "$select",
                        "id,displayName,description,membershipType,isArchived",
                    );
                    url.to_string()
                }
            };
            let mut request = Request::get(url);
            request.headers.push((
                "Prefer".to_string(),
                "include-unknown-enum-members".to_string(),
            ));
            let page: ODataPage<GraphChannel> =
                self.request_json(request, "Channel.ReadBasic.All").await?;
            Ok(TeamChannelPage {
                items: page
                    .value
                    .into_iter()
                    .map(|channel| TeamChannel {
                        id: channel.id,
                        team_id: team_id.clone(),
                        display_name: channel.display_name,
                        description: channel.description,
                        membership_type: channel
                            .membership_type
                            .unwrap_or_else(|| "standard".to_string()),
                        is_archived: channel.is_archived.unwrap_or(false),
                    })
                    .collect(),
                next_cursor: page.next_link,
            })
        })
    }

    fn pinned_channel_ids(&self) -> TeamsRemoteFuture<'_, Vec<String>> {
        Box::pin(async move {
            let session = self.auth.session().await?;
            Pins::new(&session)
                .pinned_channels()
                .await
                .map(|state| state.channel_ids)
                .map_err(map_channel_pins_error)
        })
    }

    fn set_channel_pinned(
        &self,
        channel_id: String,
        pinned: bool,
    ) -> TeamsRemoteFuture<'_, Vec<String>> {
        Box::pin(async move {
            let session = self.auth.session().await?;
            let pins = Pins::new(&session);
            let state = if pinned {
                pins.pin_channel(&channel_id).await
            } else {
                pins.unpin_channel(&channel_id).await
            };
            state
                .map(|state| state.channel_ids)
                .map_err(map_channel_pins_error)
        })
    }

    fn create_channel(
        &self,
        team_id: String,
        display_name: String,
        membership_type: String,
        owner_user_id: String,
    ) -> TeamsRemoteFuture<'_, TeamChannel> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "channels"])?;
            let mut payload = serde_json::json!({
                "displayName": display_name,
                "membershipType": membership_type
            });
            if membership_type == "private" {
                payload["members"] = serde_json::json!([{
                    "@odata.type": "#microsoft.graph.aadUserConversationMember",
                    "user@odata.bind": format!("https://graph.microsoft.com/v1.0/users('{owner_user_id}')"),
                    "roles": ["owner"]
                }]);
            }
            if membership_type == "shared" {
                payload["members"] = serde_json::json!([{
                    "@odata.type": "#microsoft.graph.aadUserConversationMember",
                    "user@odata.bind": format!("https://graph.microsoft.com/v1.0/users('{owner_user_id}')"),
                    "roles": ["owner"]
                }]);
                payload["sharedWithTeams"] = serde_json::json!([{ "id": team_id }]);
            }
            let response = self
                .request(
                    Request::with_body(Method::Post, url, payload),
                    "Channel.Create",
                )
                .await?;
            let channel = if membership_type == "shared" {
                if response.status != 202 {
                    return Err(AppError::new(
                        "channel_create",
                        "O Graph não iniciou a criação assíncrona do canal compartilhado.",
                    ));
                }
                let location = response
                    .body
                    .get("location")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        AppError::new(
                            "channel_create_operation",
                            "O Graph iniciou a criação, mas não retornou o endereço da operação.",
                        )
                    })?;
                let completed = wait_for_team_operation(
                    self,
                    location,
                    None,
                    "createChannel",
                    "Channel.Create",
                )
                .await?;
                let resource_location =
                    completed
                        .operation
                        .target_resource_location
                        .ok_or_else(|| {
                            AppError::new(
                                "channel_create_operation",
                                "O Graph concluiu a operação, mas não indicou o canal criado.",
                            )
                        })?;
                let resource_url = graph_location_url(&resource_location).map_err(|_| {
                    AppError::new(
                        "channel_create_operation",
                        "O Graph retornou um endereço inválido para o canal criado.",
                    )
                })?;
                if resource_url.query().is_some() || resource_url.fragment().is_some() {
                    return Err(AppError::new(
                        "channel_create_operation",
                        "O Graph retornou um endereço inválido para o canal criado.",
                    ));
                }
                self.get_json::<GraphChannel>(resource_url.as_str(), "Channel.ReadBasic.All")
                    .await?
            } else {
                if response.status != 201 {
                    return Err(AppError::new(
                        "channel_create",
                        "O Graph não confirmou a criação do canal.",
                    ));
                }
                serde_json::from_value::<GraphChannel>(response.body).map_err(|_| {
                    AppError::new(
                        "channel_create",
                        "O Graph criou o canal, mas retornou dados incompletos.",
                    )
                })?
            };
            if membership_type == "shared" && channel.membership_type.as_deref() != Some("shared") {
                return Err(AppError::new(
                    "channel_create",
                    "O Graph concluiu a operação, mas o canal retornado não é compartilhado.",
                ));
            }
            Ok(TeamChannel {
                id: channel.id,
                team_id,
                display_name: channel.display_name,
                description: channel.description,
                membership_type: channel
                    .membership_type
                    .unwrap_or_else(|| "standard".to_string()),
                is_archived: channel.is_archived.unwrap_or(false),
            })
        })
    }

    fn rename_channel(
        &self,
        team_id: String,
        channel_id: String,
        display_name: String,
        description: String,
    ) -> TeamsRemoteFuture<'_, TeamChannel> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "channels", &channel_id])?;
            let existing: GraphChannel = self.get_json(&url, "Channel.ReadBasic.All").await?;
            let mut request = Request::with_body(
                Method::Patch,
                url,
                serde_json::json!({ "displayName": display_name, "description": description }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self
                .request(request, "ChannelSettings.ReadWrite.All")
                .await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "channel_rename",
                    "O Graph não confirmou a alteração do nome do canal.",
                ));
            }
            Ok(TeamChannel {
                id: channel_id,
                team_id,
                display_name,
                description: (!description.is_empty()).then_some(description),
                membership_type: existing
                    .membership_type
                    .unwrap_or_else(|| "standard".to_string()),
                is_archived: existing.is_archived.unwrap_or(false),
            })
        })
    }

    fn delete_channel(&self, team_id: String, channel_id: String) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "channels", &channel_id])?;
            let response = self
                .request(Request::delete(url), "Channel.Delete.All")
                .await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "channel_delete",
                    "O Graph não confirmou a exclusão do canal.",
                ));
            }
            Ok(())
        })
    }

    fn channel_files(
        &self,
        team_id: String,
        channel_id: String,
        drive_id: Option<String>,
        folder_id: Option<String>,
        folder_name: Option<String>,
        cursor: Option<String>,
    ) -> TeamsRemoteFuture<'_, ChannelFilesPage> {
        Box::pin(async move {
            let (drive_id, folder_id, folder_name) = match (drive_id, folder_id) {
                (None, None) => {
                    let folder: GraphDriveItem = self
                        .get_json(
                            &graph_url(&[
                                "teams",
                                &team_id,
                                "channels",
                                &channel_id,
                                "filesFolder",
                            ])?,
                            "Files.Read.All",
                        )
                        .await?;
                    let drive_id = folder
                        .parent_reference
                        .and_then(|parent| parent.drive_id)
                        .ok_or_else(|| {
                            AppError::new(
                                "graph_response",
                                "O Graph não retornou a biblioteca de arquivos deste canal.",
                            )
                        })?;
                    (drive_id, folder.id, folder.name)
                }
                (Some(drive_id), Some(folder_id)) => (
                    drive_id,
                    folder_id,
                    folder_name.unwrap_or_else(|| "Arquivos".to_string()),
                ),
                _ => {
                    return Err(AppError::new(
                        "channel_files_location",
                        "A pasta de arquivos do canal está incompleta.",
                    ));
                }
            };

            let resource = ["drives", &drive_id, "items", &folder_id, "children"];
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &resource)?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&resource)?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut()
                        .append_pair("$top", CHANNEL_FILES_PAGE_SIZE)
                        .append_pair(
                            "$select",
                            "id,name,webUrl,size,lastModifiedDateTime,file,folder",
                        )
                        .append_pair("$orderby", "name");
                    url.to_string()
                }
            };
            let page: ODataPage<GraphDriveItem> = self.get_json(&url, "Files.Read").await?;
            Ok(ChannelFilesPage {
                drive_id,
                folder_id,
                folder_name,
                items: page
                    .value
                    .into_iter()
                    .map(|item| {
                        let folder = item.folder;
                        ChannelFile {
                            id: item.id,
                            name: item.name,
                            web_url: item.web_url,
                            size: item.size.unwrap_or(0),
                            last_modified_at: item.last_modified_date_time,
                            is_folder: folder.is_some(),
                            child_count: folder.and_then(|facet| facet.child_count),
                            mime_type: item.file.and_then(|facet| facet.mime_type),
                        }
                    })
                    .collect(),
                next_cursor: page.next_link,
            })
        })
    }

    fn channel_tabs(
        &self,
        team_id: String,
        channel_id: String,
    ) -> TeamsRemoteFuture<'_, Vec<TeamChannelTab>> {
        Box::pin(async move {
            let resource = ["teams", &team_id, "channels", &channel_id, "tabs"];
            let mut url = Url::parse(&graph_url(&resource)?)
                .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
            url.query_pairs_mut().append_pair("$expand", "teamsApp");

            let mut tabs = Vec::new();
            let mut next_url = Some(url.to_string());
            let mut pages = 0;
            while let Some(page_url) = next_url {
                if pages >= CHANNEL_TAB_PAGE_LIMIT {
                    return Err(AppError::new(
                        "channel_tabs_page_limit",
                        "O canal possui mais guias do que o limite de leitura desta tela.",
                    ));
                }
                if pages > 0 {
                    validate_collection_cursor(&page_url, &resource)?;
                }
                let page: ODataPage<GraphChannelTab> = self
                    .request_json(Request::get(page_url), "TeamsTab.Read.All")
                    .await?;
                tabs.extend(page.value.into_iter().map(|tab| TeamChannelTab {
                    id: tab.id,
                    display_name: tab.display_name,
                    app_name: tab.teams_app.and_then(|app| app.display_name),
                    web_url: tab.web_url,
                }));
                next_url = page.next_link;
                pages += 1;
            }
            Ok(tabs)
        })
    }

    fn delete_channel_tab(
        &self,
        team_id: String,
        channel_id: String,
        tab_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "channels", &channel_id, "tabs", &tab_id])?;
            let response = self
                .request(Request::delete(url), "TeamsTab.ReadWriteForTeam")
                .await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "channel_tab_delete",
                    "O Graph não confirmou a remoção da guia.",
                ));
            }
            Ok(())
        })
    }

    fn add_channel_website_tab(
        &self,
        team_id: String,
        channel_id: String,
        display_name: String,
        website_url: String,
    ) -> TeamsRemoteFuture<'_, TeamChannelTab> {
        Box::pin(async move {
            let installed_apps_resource = ["teams", &team_id, "installedApps"];
            let mut installed_apps_url = Url::parse(&graph_url(&installed_apps_resource)?)
                .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
            installed_apps_url
                .query_pairs_mut()
                .append_pair("$expand", "teamsAppDefinition");
            let mut next_url = Some(installed_apps_url.to_string());
            let mut visited = HashSet::new();
            let mut website_app_installed = false;
            while let Some(page_url) = next_url {
                if !visited.insert(page_url.clone()) {
                    return Err(AppError::new(
                        "graph_cursor",
                        "A paginação dos apps instalados neste time é inválida.",
                    ));
                }
                if visited.len() > CHANNEL_TAB_PAGE_LIMIT {
                    return Err(AppError::new(
                        "team_apps_page_limit",
                        "O time possui mais páginas de apps instalados do que o limite desta ação.",
                    ));
                }
                if visited.len() > 1 {
                    validate_collection_cursor(&page_url, &installed_apps_resource)?;
                }
                let page: ODataPage<GraphTeamInstalledApp> = self
                    .request_json(Request::get(page_url), "TeamsAppInstallation.ReadForTeam")
                    .await?;
                if page.value.iter().any(|app| {
                    app.teams_app_definition
                        .as_ref()
                        .and_then(|definition| definition.teams_app_id.as_deref())
                        == Some(WEBSITE_TAB_APP_ID)
                }) {
                    website_app_installed = true;
                    break;
                }
                next_url = page.next_link;
            }

            let installed_now = if website_app_installed {
                false
            } else {
                let install_url = graph_url(&installed_apps_resource)?;
                let app_binding = graph_url(&["appCatalogs", "teamsApps", WEBSITE_TAB_APP_ID])?;
                let mut request = Request::with_body(
                    Method::Post,
                    install_url,
                    json!({ "teamsApp@odata.bind": app_binding }),
                );
                request
                    .headers
                    .push(("Content-Type".to_string(), "application/json".to_string()));
                let response = self
                    .request(request, "TeamsAppInstallation.ReadWriteForTeam")
                    .await?;
                if response.status != 200 {
                    return Err(AppError::new(
                        "team_website_app_install",
                        "O Graph não confirmou a instalação do app Website neste time.",
                    ));
                }
                true
            };

            let resource = ["teams", &team_id, "channels", &channel_id, "tabs"];
            let tab_url = graph_url(&resource)?;
            let app_binding = graph_url(&["appCatalogs", "teamsApps", WEBSITE_TAB_APP_ID])?;
            let mut request = Request::with_body(
                Method::Post,
                tab_url,
                json!({
                    "displayName": display_name,
                    "teamsApp@odata.bind": app_binding,
                    "configuration": {
                        "contentUrl": website_url,
                        "websiteUrl": website_url,
                    }
                }),
            );
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self
                .request(request, "TeamsTab.Create")
                .await
                .map_err(|error| {
                    if installed_now {
                        AppError::new(
                            error.code,
                            format!(
                                "O app Website foi instalado neste time, mas a guia não foi criada. {}",
                                error.message
                            ),
                        )
                    } else {
                        error
                    }
                })?;
            if response.status != 201 {
                return Err(AppError::new(
                    "channel_tab_create",
                    if installed_now {
                        "O app Website foi instalado, mas o Graph não confirmou a criação da guia."
                    } else {
                        "O Graph não confirmou a criação da guia de site."
                    },
                ));
            }
            let tab: GraphChannelTab = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "channel_tab_create_response",
                    "O Graph retornou uma confirmação inválida. Atualize as guias do canal.",
                )
            })?;
            if tab.id.trim().is_empty() {
                return Err(AppError::new(
                    "channel_tab_create_response",
                    "O Graph não retornou o identificador da guia. Atualize as guias do canal.",
                ));
            }
            Ok(TeamChannelTab {
                id: tab.id,
                display_name: tab.display_name,
                app_name: tab.teams_app.and_then(|app| app.display_name),
                web_url: tab.web_url,
            })
        })
    }

    fn channel_messages(
        &self,
        team_id: String,
        channel_id: String,
        cursor: Option<String>,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, RemoteChannelMessagePage> {
        Box::pin(async move {
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(
                        &cursor,
                        &["teams", &team_id, "channels", &channel_id, "messages"],
                    )?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&[
                        "teams",
                        &team_id,
                        "channels",
                        &channel_id,
                        "messages",
                    ])?)
                    .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut().append_pair("$top", CHANNEL_PAGE_SIZE);
                    url.to_string()
                }
            };
            let page: ODataPage<GraphMessage> =
                self.get_json(&url, "ChannelMessage.Read.All").await?;
            Ok(RemoteChannelMessagePage {
                items: page
                    .value
                    .into_iter()
                    .map(|message| {
                        message_into_channel(message, &team_id, &channel_id, &current_user_id)
                    })
                    .collect(),
                next_link: page.next_link,
            })
        })
    }

    fn channel_replies(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        cursor: Option<String>,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, RemoteChannelReplyPage> {
        Box::pin(async move {
            let resource = [
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "messages",
                &parent_message_id,
                "replies",
            ];
            let url = match cursor {
                Some(cursor) => {
                    validate_collection_cursor(&cursor, &resource)?;
                    cursor
                }
                None => {
                    let mut url = Url::parse(&graph_url(&resource)?)
                        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
                    url.query_pairs_mut().append_pair("$top", "50");
                    url.to_string()
                }
            };
            let page: ODataPage<GraphMessage> =
                self.get_json(&url, "ChannelMessage.Read.All").await?;
            let items = page
                .value
                .into_iter()
                .map(|message| {
                    message_into_channel_reply(
                        message,
                        &team_id,
                        &channel_id,
                        &parent_message_id,
                        &current_user_id,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(RemoteChannelReplyPage {
                items,
                next_link: page.next_link,
            })
        })
    }

    fn channel_hosted_image(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: Option<String>,
        message_id: String,
        hosted_id: String,
    ) -> TeamsRemoteFuture<'_, Vec<u8>> {
        Box::pin(async move {
            let mut resource = vec!["teams", &team_id, "channels", &channel_id, "messages"];
            if let Some(parent_message_id) = parent_message_id.as_deref() {
                resource.push(parent_message_id);
                resource.push("replies");
            }
            resource.push(&message_id);
            resource.extend(["hostedContents", &hosted_id, "$value"]);
            let response = self
                .request(
                    Request::binary_get(graph_url(&resource)?).with_max_bytes(
                        crate::domain::message_content::MAX_MESSAGE_IMAGE_BYTES as u64,
                    ),
                    "ChannelMessage.Read.All",
                )
                .await?;
            let binary: super::GraphBinaryBody =
                serde_json::from_value(response.body).map_err(|_| {
                    AppError::new(
                        "channel_image_invalid",
                        "O Graph retornou dados de imagem inválidos.",
                    )
                })?;
            let bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                binary.base64.as_bytes(),
            )
            .map_err(|_| {
                AppError::new(
                    "channel_image_invalid",
                    "A imagem retornou dados inválidos.",
                )
            })?;
            let supported_type = matches!(
                binary.content_type.as_deref(),
                Some("image/png" | "image/jpeg" | "image/gif" | "image/webp")
            );
            if !supported_type
                || bytes.is_empty()
                || bytes.len() > crate::domain::message_content::MAX_MESSAGE_IMAGE_BYTES
                || !super::is_supported_image(&bytes)
            {
                return Err(AppError::new(
                    "channel_image_invalid",
                    "A imagem do canal está vazia, é muito grande ou usa um formato não suportado.",
                ));
            }
            Ok(bytes)
        })
    }

    fn send_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        body: String,
        mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelMessage> {
        Box::pin(async move {
            let url = graph_url(&["teams", &team_id, "channels", &channel_id, "messages"])?;
            let payload = if mentions.is_empty() {
                json!({"importance": graph_importance(is_important, is_urgent), "body": {"contentType": "text", "content": body}})
            } else {
                let (content, graph_mentions) = channel_message_with_mentions(&body, &mentions)?;
                json!({"importance": graph_importance(is_important, is_urgent), "body": {"contentType": "html", "content": content}, "mentions": graph_mentions})
            };
            let mut request = Request::with_body(Method::Post, url, payload);
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "ChannelMessage.Send").await?;
            if response.status != 201 {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph não confirmou a publicação da mensagem no canal.",
                ));
            }
            let message: GraphMessage = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "graph_response",
                    "O Graph publicou a mensagem, mas retornou uma resposta inválida.",
                )
            })?;
            Ok(message_into_channel(
                message,
                &team_id,
                &channel_id,
                &current_user_id,
            ))
        })
    }

    fn send_channel_file_message(
        &self,
        team_id: String,
        channel_id: String,
        body: String,
        mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
        path: String,
        name: String,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelMessage> {
        Box::pin(async move {
            let (body_html, graph_mentions) = channel_message_with_mentions(&body, &mentions)?;
            let folder = <Self as TeamsRemote>::channel_files(
                self,
                team_id.clone(),
                channel_id.clone(),
                None,
                None,
                None,
                None,
            )
            .await?;
            let uploaded: ChannelFileReference = self
                .upload_channel_file_reference(&folder.drive_id, &folder.folder_id, &path, &name)
                .await?;
            let attachment_id = uploaded.attachment_id;
            let html_body = format!("{body_html}<attachment id=\"{attachment_id}\"></attachment>");
            let attachment = json!({
                "id": attachment_id,
                "contentType": "reference",
                "contentUrl": uploaded.content_url,
                "name": uploaded.file.name,
            });
            let url = graph_url(&["teams", &team_id, "channels", &channel_id, "messages"])?;
            let mut payload = json!({
                "importance": graph_importance(is_important, is_urgent),
                "body": { "contentType": "html", "content": html_body },
                "attachments": [attachment]
            });
            if !graph_mentions.is_empty() {
                payload["mentions"] = json!(graph_mentions);
            }
            let mut request = Request::with_body(Method::Post, url, payload);
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self
                .request(request, "ChannelMessage.Send")
                .await
                .map_err(|_| {
                    AppError::new(
                        "channel_file_message_send",
                        "Não foi possível confirmar a mensagem. O arquivo pode permanecer na pasta do canal; atualize as mensagens antes de tentar novamente.",
                    )
                })?;
            if response.status != 201 {
                return Err(AppError::new(
                    "channel_file_message_send",
                    "O arquivo ficou na pasta do canal, mas o Graph não confirmou a mensagem.",
                ));
            }
            let mut message: GraphMessage =
                serde_json::from_value(response.body).map_err(|_| {
                    AppError::new(
                        "channel_file_message_send",
                        "O Graph publicou a mensagem, mas retornou uma resposta inválida.",
                    )
                })?;
            if message
                .attachments
                .as_ref()
                .is_none_or(|attachments| attachments.is_empty())
            {
                message.attachments = Some(vec![attachment]);
            }
            Ok(message_into_channel(
                message,
                &team_id,
                &channel_id,
                &current_user_id,
            ))
        })
    }

    fn send_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        body: String,
        mentions: Vec<ChannelMention>,
        is_important: bool,
        is_urgent: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelReply> {
        Box::pin(async move {
            let url = graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "messages",
                &parent_message_id,
                "replies",
            ])?;
            let payload = if mentions.is_empty() {
                json!({"importance": graph_importance(is_important, is_urgent), "body": {"contentType": "text", "content": body}})
            } else {
                let (content, graph_mentions) = channel_message_with_mentions(&body, &mentions)?;
                json!({"importance": graph_importance(is_important, is_urgent), "body": {"contentType": "html", "content": content}, "mentions": graph_mentions})
            };
            let mut request = Request::with_body(Method::Post, url, payload);
            request
                .headers
                .push(("Content-Type".to_string(), "application/json".to_string()));
            let response = self.request(request, "ChannelMessage.Send").await?;
            if response.status != 201 {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph não confirmou a publicação da resposta no canal.",
                ));
            }
            let message: GraphMessage = serde_json::from_value(response.body).map_err(|_| {
                AppError::new(
                    "graph_response",
                    "O Graph publicou a resposta, mas retornou um formato inválido.",
                )
            })?;
            message_into_channel_reply(
                message,
                &team_id,
                &channel_id,
                &parent_message_id,
                &current_user_id,
            )
        })
    }

    fn delete_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "messages",
                &message_id,
                "softDelete",
            ])?;
            let mut request = Request::get(url);
            request.method = Method::Post;
            let response = self.request(request, "ChannelMessage.ReadWrite").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph não confirmou a exclusão da mensagem no canal.",
                ));
            }
            Ok(())
        })
    }

    fn delete_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            let url = graph_url(&[
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "messages",
                &parent_message_id,
                "replies",
                &reply_id,
                "softDelete",
            ])?;
            let mut request = Request::get(url);
            request.method = Method::Post;
            let response = self.request(request, "ChannelMessage.ReadWrite").await?;
            if response.status != 204 {
                return Err(AppError::new(
                    "graph_response",
                    "O Graph não confirmou a exclusão da resposta no canal.",
                ));
            }
            Ok(())
        })
    }

    fn edit_channel_message(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
        body: String,
        expected_body: String,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            self.edit_graph_channel_message(
                &[
                    "teams",
                    &team_id,
                    "channels",
                    &channel_id,
                    "messages",
                    &message_id,
                ],
                &body,
                &expected_body,
                &current_user_id,
            )
            .await
        })
    }

    fn edit_channel_reply(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
        body: String,
        expected_body: String,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ()> {
        Box::pin(async move {
            self.edit_graph_channel_message(
                &[
                    "teams",
                    &team_id,
                    "channels",
                    &channel_id,
                    "messages",
                    &parent_message_id,
                    "replies",
                    &reply_id,
                ],
                &body,
                &expected_body,
                &current_user_id,
            )
            .await
        })
    }

    fn change_channel_message_reaction(
        &self,
        team_id: String,
        channel_id: String,
        message_id: String,
        reaction_type: String,
        remove: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelMessage> {
        Box::pin(async move {
            let resource = [
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "messages",
                &message_id,
            ];
            let message = self
                .change_graph_channel_reaction(&resource, &reaction_type, remove)
                .await?;
            Ok(message_into_channel(
                message,
                &team_id,
                &channel_id,
                &current_user_id,
            ))
        })
    }

    fn change_channel_reply_reaction(
        &self,
        team_id: String,
        channel_id: String,
        parent_message_id: String,
        reply_id: String,
        reaction_type: String,
        remove: bool,
        current_user_id: String,
    ) -> TeamsRemoteFuture<'_, ChannelReply> {
        Box::pin(async move {
            let resource = [
                "teams",
                &team_id,
                "channels",
                &channel_id,
                "messages",
                &parent_message_id,
                "replies",
                &reply_id,
            ];
            let message = self
                .change_graph_channel_reaction(&resource, &reaction_type, remove)
                .await?;
            message_into_channel_reply(
                message,
                &team_id,
                &channel_id,
                &parent_message_id,
                &current_user_id,
            )
        })
    }
}

fn team_member_into_domain(member: GraphTeamMember) -> TeamMember {
    TeamMember {
        membership_id: member.id,
        user_id: member.user_id,
        display_name: member
            .display_name
            .or_else(|| member.email.clone())
            .unwrap_or_else(|| "Membro sem nome".to_string()),
        email: member.email,
        roles: member.roles,
        is_indirect: member.original_source_membership_url.is_some(),
    }
}

fn map_channel_pins_error(error: ChatSvcError) -> AppError {
    match error {
        ChatSvcError::Session(session::Error::Api { status: 403, .. })
        | ChatSvcError::AccessDenied => AppError::new(
            "teams_channel_pins_forbidden",
            "O Teams não permitiu consultar ou alterar os canais favoritos desta conta.",
        ),
        ChatSvcError::Session(error) => map_session_error(error),
        ChatSvcError::VersionConflict => AppError::new(
            "teams_channel_pins_conflict",
            "A lista de canais favoritos mudou. Atualize e tente novamente.",
        ),
        _ => AppError::new(
            "teams_channel_pins",
            "Não foi possível sincronizar os canais favoritos do Teams.",
        ),
    }
}

impl GraphClient {
    async fn edit_graph_channel_message(
        &self,
        resource: &[&str],
        body: &str,
        expected_body: &str,
        current_user_id: &str,
    ) -> Result<(), AppError> {
        let url = graph_url(resource)?;
        let original: GraphMessage = self
            .request_json(Request::get(&url), "ChannelMessage.Read.All")
            .await?;
        let original_sender = original
            .from
            .as_ref()
            .and_then(|from| from.user.as_ref())
            .and_then(|user| user.id.as_deref());
        if original.deleted_date_time.is_some() || original_sender != Some(current_user_id) {
            return Err(AppError::new(
                "channel_message_not_editable",
                "Só é possível editar uma mensagem própria que ainda esteja disponível.",
            ));
        }
        if original
            .attachments
            .as_ref()
            .is_some_and(|items| !items.is_empty())
            || original
                .mentions
                .as_ref()
                .is_some_and(|items| !items.is_empty())
        {
            return Err(AppError::new(
                "channel_message_not_editable",
                "Mensagens com anexos ou menções não podem ser editadas nesta versão.",
            ));
        }
        let message_body = original.body.as_ref().ok_or_else(|| {
            AppError::new(
                "channel_message_not_editable",
                "Esta mensagem não contém um corpo de texto que possa ser editado.",
            )
        })?;
        if !message_body.is_plain_text_editable() {
            return Err(AppError::new(
                "channel_message_not_editable",
                "Mensagens com imagens, links ou conteúdo avançado não podem ser editadas nesta versão.",
            ));
        }
        if message_body.text() != expected_body {
            return Err(AppError::new(
                "channel_message_changed",
                "A mensagem foi alterada no Teams desde o último carregamento. Atualize o canal e tente novamente.",
            ));
        }

        let payload = json!({ "body": { "contentType": "text", "content": body } });
        let mut request = Request::with_body(Method::Patch, url, payload);
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        let response = self.request(request, "ChannelMessage.ReadWrite").await?;
        if response.status != 204 {
            return Err(AppError::new(
                "graph_response",
                "O Graph não confirmou a edição da mensagem no canal.",
            ));
        }
        Ok(())
    }

    async fn change_graph_channel_reaction(
        &self,
        resource: &[&str],
        reaction_type: &str,
        remove: bool,
    ) -> Result<GraphMessage, AppError> {
        let message_url = graph_url(resource)?;
        let mut action_resource = resource.to_vec();
        action_resource.push(if remove {
            "unsetReaction"
        } else {
            "setReaction"
        });
        let action_url = graph_url(&action_resource)?;
        let payload = json!({"reactionType": reaction_type});
        let mut request = Request::with_body(Method::Post, action_url, payload);
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));
        let response = self.request(request, "ChannelMessage.Send").await?;
        if response.status != 204 {
            return Err(AppError::new(
                "graph_response",
                "O Graph não confirmou a alteração da reação no canal.",
            ));
        }
        self.get_json(&message_url, "ChannelMessage.Read.All").await
    }
}

fn validate_collection_cursor(value: &str, resource: &[&str]) -> Result<(), AppError> {
    validate_graph_url(value)?;
    let expected = Url::parse(&graph_url(resource)?)
        .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
    let actual = Url::parse(value)
        .map_err(|_| AppError::new("graph_cursor", "O cursor de paginação está inválido."))?;
    if actual.path() != expected.path() {
        return Err(AppError::new(
            "graph_cursor",
            "O cursor de paginação não pertence a esta lista.",
        ));
    }
    Ok(())
}

fn message_into_channel(
    message: GraphMessage,
    team_id: &str,
    channel_id: &str,
    current_user_id: &str,
) -> ChannelMessage {
    let content = channel_body_media(&message, team_id, channel_id, None);
    let reactions = aggregate_channel_reactions(
        message.reactions.unwrap_or_default(),
        current_user_id,
        team_id,
        channel_id,
        None,
        &message.id,
    );
    let attachments = if message.deleted_date_time.is_some() {
        Vec::new()
    } else {
        message
            .attachments
            .unwrap_or_default()
            .into_iter()
            .filter_map(|attachment| {
                if attachment
                    .get("contentType")
                    .and_then(serde_json::Value::as_str)
                    != Some("reference")
                {
                    return None;
                }
                let id = attachment
                    .get("id")
                    .and_then(serde_json::Value::as_str)?
                    .to_string();
                let name = attachment
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or("Arquivo")
                    .to_string();
                let web_url = attachment
                    .get("contentUrl")
                    .and_then(serde_json::Value::as_str)
                    .and_then(super::sharepoint_file_url)
                    .map(|url| url.to_string());
                Some(ChannelMessageAttachment { id, name, web_url })
            })
            .collect()
    };
    let sender = message.from.and_then(|from| from.user);
    let sender_id = sender.as_ref().and_then(|user| user.id.clone());
    let sender_name = sender
        .and_then(|user| user.display_name)
        .unwrap_or_else(|| "Microsoft Teams".to_string());
    let body = if message.deleted_date_time.is_some() {
        "Mensagem excluída".to_string()
    } else {
        message
            .body
            .as_ref()
            .map(super::GraphBody::text)
            .unwrap_or_default()
    };
    let created_at = message
        .created_date_time
        .or(message.last_modified_date_time)
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
    let is_system = message
        .message_type
        .as_deref()
        .is_some_and(|kind| kind != "message");
    let is_important = matches!(message.importance.as_deref(), Some("high" | "urgent"));

    ChannelMessage {
        id: message.id,
        team_id: team_id.to_string(),
        channel_id: channel_id.to_string(),
        is_mine: sender_id.as_deref().is_some_and(|id| id == current_user_id),
        sender_id,
        sender_name,
        body,
        created_at: chrono::DateTime::parse_from_rfc3339(&created_at)
            .map(|date| {
                date.with_timezone(&chrono::Utc)
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            })
            .unwrap_or(created_at),
        delivery_state: if message.deleted_date_time.is_some() {
            "deleted"
        } else if is_system {
            "system"
        } else {
            "sent"
        }
        .to_string(),
        is_important,
        is_urgent: message.importance.as_deref() == Some("urgent"),
        reactions,
        attachments,
        content,
    }
}

fn escape_channel_message_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn graph_importance(is_important: bool, is_urgent: bool) -> &'static str {
    if is_urgent {
        "urgent"
    } else if is_important {
        "high"
    } else {
        "normal"
    }
}

fn channel_message_with_mentions(
    body: &str,
    mentions: &[ChannelMention],
) -> Result<(String, Vec<serde_json::Value>), AppError> {
    let mut ordered = mentions.to_vec();
    ordered.sort_by_key(|mention| mention.start);
    let mut cursor = 0usize;
    let mut html = String::new();
    let mut graph_mentions = Vec::with_capacity(ordered.len());
    for (id, mention) in ordered.iter().enumerate() {
        let start = utf16_offset_to_byte(body, mention.start).ok_or_else(|| {
            AppError::new(
                "channel_mention_range",
                "A posição da menção não corresponde à mensagem.",
            )
        })?;
        let end = utf16_offset_to_byte(body, mention.start.saturating_add(mention.length))
            .ok_or_else(|| {
                AppError::new(
                    "channel_mention_range",
                    "A posição da menção não corresponde à mensagem.",
                )
            })?;
        if mention.length == 0
            || start < cursor
            || end <= start
            || end > body.len()
            || !body[start..end].starts_with('@')
            || body[start + 1..end] != mention.display_name
            || mention.user_id.trim().is_empty()
            || mention.display_name.trim().is_empty()
        {
            return Err(AppError::new(
                "channel_mention_range",
                "A menção não corresponde a um nome válido na mensagem.",
            ));
        }
        html.push_str(&escape_channel_message_html(&body[cursor..start]).replace('\n', "<br>"));
        html.push_str(&format!(
            "<at id=\"{id}\">{}</at>",
            escape_channel_message_html(&body[start + 1..end])
        ));
        let mentioned = match mention.kind {
            crate::domain::teams::ChannelMentionKind::User => json!({
                "user": {
                    "id": mention.user_id,
                    "displayName": mention.display_name,
                    "userIdentityType": "aadUser"
                }
            }),
            crate::domain::teams::ChannelMentionKind::Team => json!({
                "conversation": {
                    "id": mention.user_id,
                    "displayName": mention.display_name,
                    "conversationIdentityType": "team"
                }
            }),
        };
        graph_mentions.push(json!({
            "id": id,
            "mentionText": mention.display_name,
            "mentioned": mentioned
        }));
        cursor = end;
    }
    html.push_str(&escape_channel_message_html(&body[cursor..]).replace('\n', "<br>"));
    Ok((html, graph_mentions))
}

fn utf16_offset_to_byte(value: &str, offset: usize) -> Option<usize> {
    let mut units = 0usize;
    for (byte, character) in value.char_indices() {
        if units == offset {
            return Some(byte);
        }
        units += character.len_utf16();
        if units > offset {
            return None;
        }
    }
    (units == offset).then_some(value.len())
}

fn message_into_channel_reply(
    message: GraphMessage,
    team_id: &str,
    channel_id: &str,
    parent_message_id: &str,
    current_user_id: &str,
) -> Result<ChannelReply, AppError> {
    if message
        .reply_to_id
        .as_deref()
        .is_some_and(|reply_to_id| reply_to_id != parent_message_id)
    {
        return Err(AppError::new(
            "graph_response",
            "O Graph retornou uma resposta de outra conversa do canal.",
        ));
    }
    let content = channel_body_media(&message, team_id, channel_id, Some(parent_message_id));
    let reactions = aggregate_channel_reactions(
        message.reactions.unwrap_or_default(),
        current_user_id,
        team_id,
        channel_id,
        Some(parent_message_id),
        &message.id,
    );
    let sender = message.from.and_then(|from| from.user);
    let sender_id = sender.as_ref().and_then(|user| user.id.clone());
    let sender_name = sender
        .and_then(|user| user.display_name)
        .unwrap_or_else(|| "Microsoft Teams".to_string());
    let body = if message.deleted_date_time.is_some() {
        "Mensagem excluída".to_string()
    } else {
        message
            .body
            .as_ref()
            .map(super::GraphBody::text)
            .unwrap_or_default()
    };
    let created_at = message
        .created_date_time
        .or(message.last_modified_date_time)
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
    let is_system = message
        .message_type
        .as_deref()
        .is_some_and(|kind| kind != "message");
    let is_important = matches!(message.importance.as_deref(), Some("high" | "urgent"));

    Ok(ChannelReply {
        id: message.id,
        team_id: team_id.to_string(),
        channel_id: channel_id.to_string(),
        parent_message_id: parent_message_id.to_string(),
        is_mine: sender_id.as_deref().is_some_and(|id| id == current_user_id),
        sender_id,
        sender_name,
        body,
        created_at: chrono::DateTime::parse_from_rfc3339(&created_at)
            .map(|date| {
                date.with_timezone(&chrono::Utc)
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            })
            .unwrap_or(created_at),
        delivery_state: if message.deleted_date_time.is_some() {
            "deleted"
        } else if is_system {
            "system"
        } else {
            "sent"
        }
        .to_string(),
        is_important,
        is_urgent: message.importance.as_deref() == Some("urgent"),
        reactions,
        content,
    })
}

fn channel_body_media(
    message: &GraphMessage,
    team: &str,
    channel: &str,
    parent: Option<&str>,
) -> crate::domain::message_content::MessageContent {
    if message.deleted_date_time.is_none()
        && let Some(body) = message
            .body
            .as_ref()
            .filter(|body| body.content_type.as_deref() == Some("html"))
    {
        return super::message_content::parse_channel_media_content(
            body.content.as_deref().unwrap_or_default(),
            message.attachments.clone().unwrap_or_default(),
            message.mentions.clone().unwrap_or_default(),
            team,
            channel,
            parent,
            &message.id,
        );
    }
    Default::default()
}
