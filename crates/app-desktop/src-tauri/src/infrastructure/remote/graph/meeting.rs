use chrono::{Duration, Local};

use crate::{
    application::meeting_engine::{MeetingRemote, MeetingRemoteFuture},
    domain::meeting::InstantMeeting,
    errors::AppError,
};

use super::{GraphClient, teams_meeting_url};

impl GraphClient {
    pub async fn prepare_instant_meeting(&self) -> Result<(), AppError> {
        self.chat_service.prepare_meet_now().await
    }

    pub async fn create_instant_meeting(&self, title: &str) -> Result<InstantMeeting, AppError> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 250 {
            return Err(AppError::new(
                "meeting_title",
                "Informe um título de reunião com até 250 caracteres.",
            ));
        }

        // Keep the calendar date in the user's local zone. The meeting is
        // immediate, and serializing UTC here can cross midnight even while
        // the user is still on the previous local day.
        let now = Local::now();
        let meeting = self.chat_service.create_meet_now(title).await?;
        let join_url = meeting
            .pointer("/links/join")
            .or_else(|| meeting.get("meetingUrl"))
            .and_then(serde_json::Value::as_str)
            .and_then(teams_meeting_url)
            .ok_or_else(|| {
                AppError::new(
                    "meeting_url",
                    "O Teams criou a reunião, mas não retornou um link válido para entrar.",
                )
            })?;

        let meeting_code = find_text(&meeting, &["joinMeetingId", "meetingCode"])
            .map(|value| value.replace(' ', ""));
        let passcode = find_text(&meeting, &["passcode"]);
        let meeting_data = match meeting_code {
            Some(code) => serde_json::json!({
                "meetingCode": code,
                "passcode": passcode,
                "meetingUrl": join_url,
            }),
            None => serde_json::json!({ "meetingUrl": join_url }),
        };

        Ok(InstantMeeting {
            id: meeting
                .get("id")
                .or_else(|| meeting.get("meetingId"))
                .and_then(serde_json::Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            title: meeting
                .get("subject")
                .and_then(serde_json::Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or(title)
                .to_owned(),
            starts_at: now.to_rfc3339(),
            ends_at: (now + Duration::hours(1)).to_rfc3339(),
            join_url: join_url.to_string(),
            meeting_data,
            attendee_count: 0,
            attendee_list_loaded: false,
        })
    }
}

fn find_text(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    match value {
        serde_json::Value::Object(object) => {
            for key in keys {
                if let Some(text) = object.get(*key).and_then(serde_json::Value::as_str) {
                    if !text.trim().is_empty() {
                        return Some(text.to_owned());
                    }
                }
            }
            object.values().find_map(|child| find_text(child, keys))
        }
        serde_json::Value::Array(items) => items.iter().find_map(|child| find_text(child, keys)),
        _ => None,
    }
}

impl MeetingRemote for GraphClient {
    fn prepare_standalone_meeting(&self) -> MeetingRemoteFuture<'_, ()> {
        Box::pin(async move { GraphClient::prepare_instant_meeting(self).await })
    }

    fn create_standalone_meeting(&self, title: String) -> MeetingRemoteFuture<'_, InstantMeeting> {
        Box::pin(async move { GraphClient::create_instant_meeting(self, &title).await })
    }
}
