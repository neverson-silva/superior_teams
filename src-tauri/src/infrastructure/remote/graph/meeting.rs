use chrono::{Duration, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::json;
use session::{Method, Request};
use std::collections::HashSet;

use crate::{
    application::meeting_engine::{MeetingParticipantSource, MeetingRemote, MeetingRemoteFuture},
    domain::{meeting::InstantMeeting, message::same_user},
    errors::AppError,
};

use super::{
    GraphChatMember, GraphClient, ODataPage, chat_members_url, graph_url, teams_meeting_url,
    validate_graph_collection_cursor,
};

const MEETING_CHAT_MEMBER_PAGE_LIMIT: usize = 10;

impl GraphClient {
    pub async fn create_instant_meeting(
        &self,
        title: &str,
        attendee_ids: &[String],
    ) -> Result<InstantMeeting, AppError> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 250 {
            return Err(AppError::new(
                "meeting_title",
                "Informe um título de reunião com até 250 caracteres.",
            ));
        }
        let mut seen_attendees = std::collections::HashSet::new();
        let attendees = attendee_ids
            .iter()
            .filter(|id| {
                !id.trim().is_empty()
                    && id.len() <= 512
                    && !id.chars().any(char::is_control)
                    && seen_attendees.insert(id.to_ascii_lowercase())
            })
            .map(|id| {
                json!({
                    "identity": { "user": { "id": id } },
                    "role": "attendee"
                })
            })
            .collect::<Vec<_>>();

        let starts_at = Utc::now();
        let ends_at = starts_at + Duration::hours(1);
        let url = graph_url(&["me", "onlineMeetings"])?;
        let mut request = Request::with_body(
            Method::Post,
            url,
            json!({
                "startDateTime": starts_at.to_rfc3339_opts(SecondsFormat::Secs, true),
                "endDateTime": ends_at.to_rfc3339_opts(SecondsFormat::Secs, true),
                "subject": title,
                "participants": { "attendees": attendees },
            }),
        );
        request
            .headers
            .push(("Content-Type".to_string(), "application/json".to_string()));

        let response = self.request(request, "OnlineMeetings.ReadWrite").await?;
        if response.status != 201 {
            return Err(AppError::new(
                "graph_response",
                "O Microsoft Graph não confirmou a criação da reunião.",
            ));
        }
        let meeting: GraphOnlineMeeting = serde_json::from_value(response.body).map_err(|_| {
            AppError::new(
                "graph_response",
                "O Graph criou a reunião, mas retornou dados incompletos.",
            )
        })?;
        let join_url = teams_meeting_url(&meeting.join_web_url).ok_or_else(|| {
            AppError::new("meeting_url", "O link retornado pelo Graph é inválido.")
        })?;
        if meeting.id.trim().is_empty() {
            return Err(AppError::new(
                "graph_response",
                "O Graph criou a reunião, mas não retornou seu identificador.",
            ));
        }

        Ok(InstantMeeting {
            id: meeting.id,
            title: meeting.subject.unwrap_or_else(|| title.to_owned()),
            starts_at: meeting
                .start_date_time
                .unwrap_or_else(|| starts_at.to_rfc3339()),
            ends_at: meeting
                .end_date_time
                .unwrap_or_else(|| ends_at.to_rfc3339()),
            join_url: join_url.to_string(),
            attendee_count: meeting
                .participants
                .map(|participants| participants.attendees.len())
                .unwrap_or_default(),
            attendee_list_loaded: false,
        })
    }
}

impl MeetingRemote for GraphClient {
    fn create_standalone_meeting(
        &self,
        title: String,
        attendee_ids: Vec<String>,
    ) -> MeetingRemoteFuture<'_, InstantMeeting> {
        Box::pin(
            async move { GraphClient::create_instant_meeting(self, &title, &attendee_ids).await },
        )
    }
}

impl MeetingParticipantSource for GraphClient {
    fn chat_meeting_participant_ids(
        &self,
        chat_id: String,
    ) -> MeetingRemoteFuture<'_, Vec<String>> {
        Box::pin(async move {
            let current_user_id = self.get_current_user().await?.id;
            let resource = ["chats", &chat_id, "members"];
            let mut next_url = Some(chat_members_url(&chat_id)?);
            let mut visited = HashSet::new();
            let mut attendee_ids = Vec::new();
            let mut seen_attendees = HashSet::new();
            while let Some(page_url) = next_url {
                if !visited.insert(page_url.clone()) {
                    return Err(crate::errors::AppError::new(
                        "graph_cursor",
                        "A paginação dos participantes do chat é inválida.",
                    ));
                }
                if visited.len() > MEETING_CHAT_MEMBER_PAGE_LIMIT {
                    return Err(crate::errors::AppError::new(
                        "meeting_member_page_limit",
                        "A conversa tem mais páginas de participantes do que o limite desta ação.",
                    ));
                }
                if visited.len() > 1 {
                    validate_graph_collection_cursor(&page_url, &resource)?;
                }
                let page: ODataPage<GraphChatMember> = self
                    .request_json(Request::get(page_url), "Chat.ReadBasic")
                    .await?;
                for member in page.value {
                    let Some(user_id) = member.user_id else {
                        continue;
                    };
                    if user_id.trim().is_empty()
                        || user_id.len() > 512
                        || user_id.chars().any(char::is_control)
                        || same_user(&user_id, &current_user_id)
                        || !seen_attendees.insert(user_id.to_ascii_lowercase())
                    {
                        continue;
                    }
                    attendee_ids.push(user_id);
                }
                next_url = page.next_link;
            }
            Ok(attendee_ids)
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphOnlineMeeting {
    id: String,
    subject: Option<String>,
    start_date_time: Option<String>,
    end_date_time: Option<String>,
    join_web_url: String,
    participants: Option<GraphMeetingParticipants>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphMeetingParticipants {
    #[serde(default)]
    attendees: Vec<serde_json::Value>,
}
