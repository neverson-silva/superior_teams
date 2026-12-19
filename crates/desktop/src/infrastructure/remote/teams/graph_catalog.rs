use super::*;
use crate::domain::teams::{Team, TeamChannel};
use crate::domain::user::DirectoryPerson;
use crate::startup_trace::TraceHttpRequest as _;

const MAX_GRAPH_COLLECTION_PAGES: usize = 100;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphJoinedTeam {
    id: String,
    display_name: String,
    description: Option<String>,
    is_archived: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamChannel {
    id: String,
    display_name: String,
    description: Option<String>,
    #[serde(default)]
    membership_type: String,
    is_archived: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamChannelTab {
    id: String,
    display_name: String,
    web_url: Option<String>,
    teams_app: Option<GraphTeamChannelTabApp>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphTeamChannelTabApp {
    display_name: Option<String>,
}

impl StartupData {
    pub(super) async fn chat_user_org_chart(
        &self,
        user_id: &str,
    ) -> Result<serde_json::Value, AppError> {
        let encoded = urlencoding_segment(user_id);
        let manager_path = format!("/users/{encoded}/manager?$select=id,displayName,jobTitle");
        let reports_path =
            format!("/users/{encoded}/directReports?$select=id,displayName,jobTitle&$top=50");
        let reports_route = format!("/users/{encoded}/directReports");
        let (manager, reports) = tokio::join!(
            self.get_json::<serde_json::Value>(&manager_path, "User.ReadBasic.All"),
            self.read_graph_collection::<serde_json::Value>(
                &reports_path,
                &reports_route,
                "User.ReadBasic.All",
            ),
        );
        let person = |value: &serde_json::Value| {
            let id = value.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(serde_json::json!({
                "id": id,
                "displayName": value.get("displayName").and_then(serde_json::Value::as_str),
                "jobTitle": value.get("jobTitle").and_then(serde_json::Value::as_str),
            }))
        };
        let manager = manager.ok().as_ref().and_then(person);
        let reports = reports
            .ok()
            .map(|page| page.iter().filter_map(person).take(100).collect::<Vec<_>>())
            .unwrap_or_default();
        Ok(serde_json::json!({
            "manager": manager,
            "directReports": reports,
        }))
    }

    pub async fn load_team_channel_groups(&self) -> Result<Vec<TeamChannelGroup>, AppError> {
        let rows = self.load_joined_team_channels().await?;
        Ok(rows
            .into_iter()
            .map(|(team, channels, _error)| TeamChannelGroup { team, channels })
            .collect())
    }

    /// Loads the joined Teams catalog and every team's channels.
    ///
    /// Channel failures are isolated to their team. The returned tuple keeps
    /// the team and any channels loaded before a failure, with that team's
    /// error in the final field. A failure to load the joined Teams catalog
    /// remains a top-level error because the set of teams is then unknown.
    pub async fn load_joined_team_channels(
        &self,
    ) -> Result<Vec<(Team, Vec<TeamChannel>, Option<AppError>)>, AppError> {
        let joined_teams = self
            .read_graph_collection::<GraphJoinedTeam>(
                "/me/joinedTeams?$select=id,displayName,description,isArchived&$top=100",
                "/me/joinedTeams",
                "Team.ReadBasic.All",
            )
            .await?;

        let mut result = Vec::with_capacity(joined_teams.len());
        for graph_team in joined_teams {
            let team = Team {
                id: graph_team.id,
                display_name: graph_team.display_name,
                description: graph_team.description,
                is_archived: graph_team.is_archived.unwrap_or(false),
            };
            let (channels, error) = self.load_team_channels(&team.id).await;
            result.push((team, channels, error));
        }
        Ok(result)
    }

    /// Reads channel tabs through the documented Microsoft Graph v1.0 tabs
    /// collection. The native Files tab is intentionally not synthesized here:
    /// Graph does not return it as a tab.
    pub async fn load_channel_tabs(
        &self,
        team_id: &str,
        channel_id: &str,
    ) -> Result<Vec<crate::domain::teams::TeamChannelTab>, AppError> {
        let route = format!(
            "/teams/{}/channels/{}/tabs",
            urlencoding_segment(team_id),
            urlencoding_segment(channel_id),
        );
        let path = format!("{route}?$expand=teamsApp");
        let tabs = self
            .read_graph_collection::<GraphTeamChannelTab>(&path, &route, "TeamsTab.Read.All")
            .await?;
        Ok(tabs
            .into_iter()
            .map(|tab| crate::domain::teams::TeamChannelTab {
                id: tab.id,
                display_name: tab.display_name,
                app_name: tab.teams_app.and_then(|app| app.display_name),
                web_url: tab.web_url,
            })
            .collect())
    }

    async fn load_team_channels(&self, team_id: &str) -> (Vec<TeamChannel>, Option<AppError>) {
        let encoded_team_id = urlencoding_segment(team_id);
        let route = format!("/teams/{encoded_team_id}/channels");
        let mut path =
            format!("{route}?$select=id,displayName,description,membershipType,isArchived&$top=50");
        let mut seen_links = std::collections::HashSet::new();
        let mut channels = Vec::new();

        for page_index in 0..MAX_GRAPH_COLLECTION_PAGES {
            let page: ODataPage<GraphTeamChannel> =
                match self.get_json(&path, "Channel.ReadBasic.All").await {
                    Ok(page) => page,
                    Err(error) => return (channels, Some(error)),
                };
            channels.extend(page.value.into_iter().map(|channel| TeamChannel {
                id: channel.id,
                team_id: team_id.to_owned(),
                display_name: channel.display_name,
                description: channel.description,
                membership_type: channel.membership_type,
                is_archived: channel.is_archived.unwrap_or(false),
            }));

            let Some(next_link) = page.next_link else {
                return (channels, None);
            };
            if let Err(error) = validate_graph_cursor(&next_link, &route) {
                return (channels, Some(error));
            }
            if !seen_links.insert(next_link.clone()) {
                return (
                    channels,
                    Some(AppError::new(
                        "graph_cursor_invalid",
                        "Microsoft Graph repetiu um cursor de paginação.",
                    )),
                );
            }
            if page_index + 1 == MAX_GRAPH_COLLECTION_PAGES {
                return (
                    channels,
                    Some(AppError::new(
                        "graph_catalog_page_limit",
                        "O catálogo do Microsoft Graph excedeu o limite de páginas.",
                    )),
                );
            }
            path = next_link;
        }

        (
            channels,
            Some(AppError::new(
                "graph_catalog_page_limit",
                "O catálogo do Microsoft Graph excedeu o limite de páginas.",
            )),
        )
    }

    pub async fn read_channel_post_threads(
        &self,
        team_id: &str,
        channel_id: &str,
        current_user_id: &str,
    ) -> Result<Vec<ChannelPostThread>, AppError> {
        let path = format!(
            "/teams/{}/channels/{}/messages?$top=50&$expand=replies",
            urlencoding_segment(team_id),
            urlencoding_segment(channel_id),
        );
        let page: ODataPage<GraphMessage> = self.get_json(&path, "ChannelMessage.Read.All").await?;
        let mut threads = page
            .value
            .into_iter()
            .map(|message| message.into_channel_thread(team_id, channel_id, current_user_id))
            .collect::<Vec<_>>();
        threads.sort_by(|left, right| {
            channel_thread_activity_at(right)
                .cmp(channel_thread_activity_at(left))
                .then_with(|| right.post.id.cmp(&left.post.id))
        });
        Ok(threads)
    }

    pub async fn create_channel_entry(
        &self,
        team_id: &str,
        channel_id: &str,
        subject: &str,
        body: &str,
        current_user_id: &str,
    ) -> Result<ChannelPostThread, AppError> {
        let subject = subject.trim();
        let mut payload = json!({
            "body": {
                "contentType": "text",
                "content": body.trim(),
            }
        });
        if !subject.is_empty() {
            payload["subject"] = json!(subject);
        }
        let path = format!(
            "/teams/{}/channels/{}/messages",
            urlencoding_segment(team_id),
            urlencoding_segment(channel_id),
        );
        let message: GraphMessage = self
            .post_json(&path, payload, "ChannelMessage.Send")
            .await?;
        Ok(message.into_channel_thread(team_id, channel_id, current_user_id))
    }

    pub async fn append_channel_response(
        &self,
        team_id: &str,
        channel_id: &str,
        parent_message_id: &str,
        body: &str,
        current_user_id: &str,
    ) -> Result<ChannelReply, AppError> {
        let path = format!(
            "/teams/{}/channels/{}/messages/{}/replies",
            urlencoding_segment(team_id),
            urlencoding_segment(channel_id),
            urlencoding_segment(parent_message_id),
        );
        let payload = json!({
            "body": {
                "contentType": "text",
                "content": body.trim(),
            }
        });
        let response: GraphMessage = self
            .post_json(&path, payload, "ChannelMessage.Send")
            .await?;
        let message = response.into_domain(
            &crate::domain::teams::channel_history_key(team_id, channel_id),
            current_user_id,
        );
        Ok(ChannelReply {
            id: message.id,
            team_id: team_id.to_owned(),
            channel_id: channel_id.to_owned(),
            parent_message_id: parent_message_id.to_owned(),
            sender_id: message.sender_id,
            sender_name: message.sender_name,
            body: message.body,
            created_at: message.created_at,
            is_mine: message.is_mine,
            delivery_state: message.delivery_state,
            is_important: message.is_important,
            is_urgent: message.is_urgent,
            reactions: message.reactions,
            content: message.content,
        })
    }

    async fn read_graph_collection<T>(
        &self,
        first_path: &str,
        expected_path: &str,
        permission: &str,
    ) -> Result<Vec<T>, AppError>
    where
        T: for<'de> Deserialize<'de>,
    {
        let mut path = first_path.to_owned();
        let mut seen_links = std::collections::HashSet::new();
        let mut values = Vec::new();

        for page_index in 0..MAX_GRAPH_COLLECTION_PAGES {
            let page: ODataPage<T> = self.get_json(&path, permission).await?;
            values.extend(page.value);

            let Some(next_link) = page.next_link else {
                return Ok(values);
            };
            validate_graph_cursor(&next_link, expected_path)?;
            if !seen_links.insert(next_link.clone()) {
                return Err(AppError::new(
                    "graph_cursor_invalid",
                    "Microsoft Graph repetiu um cursor de paginação.",
                ));
            }
            if page_index + 1 == MAX_GRAPH_COLLECTION_PAGES {
                return Err(AppError::new(
                    "graph_catalog_page_limit",
                    "O catálogo do Microsoft Graph excedeu o limite de páginas.",
                ));
            }
            path = next_link;
        }

        Err(AppError::new(
            "graph_catalog_page_limit",
            "O catálogo do Microsoft Graph excedeu o limite de páginas.",
        ))
    }

    pub async fn search_directory_people(
        &self,
        query: &str,
    ) -> Result<Vec<DirectoryPerson>, AppError> {
        let query = query.trim();
        if query.chars().count() < 2 || query.chars().count() > 100 {
            return Err(AppError::new(
                "directory_query",
                "Digite entre 2 e 100 caracteres para buscar pessoas.",
            ));
        }
        if query.chars().any(char::is_control) {
            return Err(AppError::new(
                "directory_query",
                "A busca contém caracteres inválidos.",
            ));
        }

        let escaped = query.replace('\\', "\\\\").replace('"', "\\\"");
        let search = format!("\"displayName:{escaped}\" OR \"mail:{escaped}\"");
        let mut url = Url::parse(&format!("{GRAPH_ROOT}/users"))
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        url.query_pairs_mut()
            .append_pair("$search", &search)
            .append_pair("$count", "true")
            .append_pair("$orderby", "displayName")
            .append_pair("$top", "8")
            .append_pair("$select", "id,displayName,mail,userPrincipalName");

        let token = self
            .auth
            .access_token("https://graph.microsoft.com", "User.ReadBasic.All")
            .await
            .map_err(auth_app_error)?;
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .header("ConsistencyLevel", "eventual")
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "graph_connection",
                    "Não foi possível conectar ao Microsoft Graph.",
                )
            })?;
        let status = response.status();
        self.auth.note_unrecovered_auth_status(status);
        if !status.is_success() {
            let message = response.text().await.unwrap_or_default();
            return Err(AppError::new(
                if status.as_u16() == 401 {
                    "auth_required"
                } else if status.as_u16() == 403 {
                    "graph_permission"
                } else {
                    "graph_http"
                },
                format!(
                    "Microsoft Graph respondeu HTTP {}: {}",
                    status.as_u16(),
                    message.chars().take(500).collect::<String>()
                ),
            ));
        }
        let page: ODataPage<GraphDirectoryUser> = response.json().await.map_err(|_| {
            AppError::new(
                "graph_response",
                "A resposta de pesquisa do diretório é inválida.",
            )
        })?;
        let mut people = page
            .value
            .into_iter()
            .take(8)
            .map(|user| DirectoryPerson {
                id: user.id,
                display_name: user.display_name,
                mail: user.mail,
                user_principal_name: user.user_principal_name,
                image_url: None,
                presence: None,
            })
            .collect::<Vec<_>>();

        if !people.is_empty() {
            let user_ids = people
                .iter()
                .map(|person| person.id.clone())
                .collect::<Vec<_>>();
            let (photos, presence) = tokio::join!(
                self.chat_avatar_photos(user_ids.clone()),
                crate::infrastructure::remote::teams_presence::lookup(&self.auth, &user_ids),
            );
            let photos = photos.unwrap_or_default();
            let presence = presence
                .unwrap_or_default()
                .into_iter()
                .map(|snapshot| (snapshot.user_id.to_ascii_lowercase(), snapshot.availability))
                .collect::<std::collections::HashMap<_, _>>();

            for person in &mut people {
                person.image_url = photos
                    .get(&crate::infrastructure::remote::teams::profile_photo_key(
                        &person.id,
                    ))
                    .and_then(Clone::clone);
                person.presence = presence.get(&person.id.to_ascii_lowercase()).cloned();
            }
        }

        Ok(people)
    }

    pub(super) async fn list_graph_chats_page(
        &self,
        current_user_id: &str,
    ) -> Result<RemoteChatPage, AppError> {
        let page: ODataPage<GraphChat> = self
            .get_json(
                "/me/chats?$top=50&$expand=members,lastMessagePreview&$orderby=lastMessagePreview/createdDateTime%20desc",
                "Chat.ReadBasic",
            )
            .await?;
        let mut conversations = page
            .value
            .into_iter()
            .enumerate()
            .filter(|(_, chat)| {
                !chat.chat_type.eq_ignore_ascii_case("oneOnOne")
                    || !is_self_direct_chat(&chat.id, current_user_id)
            })
            .map(|(index, chat)| chat.into_domain(current_user_id, index))
            .collect::<Vec<_>>();
        self.fill_chat_service_conversation_names(&mut conversations, current_user_id)
            .await;
        let next_link = page
            .next_link
            .filter(|link| validate_graph_cursor(link, "/me/chats").is_ok());
        Ok(RemoteChatPage {
            conversations,
            next_link,
            display_user_id: None,
        })
    }
}

fn channel_thread_activity_at(thread: &ChannelPostThread) -> &str {
    thread
        .replies
        .last()
        .map(|reply| reply.created_at.as_str())
        .unwrap_or(thread.post.created_at.as_str())
}
