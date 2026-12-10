use super::*;
use serde_json::json;

impl StartupData {
    pub fn new(auth: AuthService) -> Self {
        Self::with_media_token_cache(auth, TeamsMediaTokenCache::default())
    }

    pub fn with_media_token_cache(
        auth: AuthService,
        media_token_cache: TeamsMediaTokenCache,
    ) -> Self {
        Self {
            auth,
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            media_http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            media_token_cache,
        }
    }

    /// Creates a real Teams instant meeting using the same Meet Now service
    /// contract as the desktop client. The caller receives only the validated
    /// join URL and the meeting coordinates needed by the signaling layer.

    /// Creates a real Teams instant meeting using the same Meet Now service
    /// contract as the desktop client. The caller receives only the validated
    /// join URL and the meeting coordinates needed by the signaling layer.
    pub async fn create_instant_meeting(&self, title: &str) -> Result<InstantMeeting, AppError> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 250 {
            return Err(AppError::new(
                "meeting_title",
                "Informe um título de reunião com até 250 caracteres.",
            ));
        }

        let (mut skype_token, mut middle_tier) = self.meet_now_skype_token(false).await?;
        let mut aad_token = self
            .auth
            .access_token(TEAMS_SPACES_RESOURCE, "user_impersonation")
            .await
            .map_err(auth_app_error)?;
        let mut response = self
            .request_meet_now(&middle_tier, &aad_token, &skype_token, title)
            .await?;
        if response.status().as_u16() == 401 {
            // A 401 can be the short-lived Skype token being rejected after
            // the AAD token was accepted. Refresh both audiences and retry
            // this single idempotency-free create request once.
            (skype_token, middle_tier) = self.meet_now_skype_token(true).await?;
            aad_token = self
                .auth
                .refresh_access_token(TEAMS_SPACES_RESOURCE, "user_impersonation")
                .await
                .map_err(auth_app_error)?;
            response = self
                .request_meet_now(&middle_tier, &aad_token, &skype_token, title)
                .await?;
        }

        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let error = body.get("error").unwrap_or(&body);
            let detail = error
                .get("message")
                .and_then(Value::as_str)
                .filter(|message| !message.trim().is_empty());
            let code = error.get("code").and_then(Value::as_str);
            let request_id = error
                .get("innerError")
                .or_else(|| error.get("innererror"))
                .and_then(|inner| inner.get("request-id").or_else(|| inner.get("requestId")))
                .or_else(|| error.get("requestId"))
                .and_then(Value::as_str);
            let mut message = if status.as_u16() == 403 {
                "O Teams recusou a criação da reunião instantânea (HTTP 403).".to_owned()
            } else {
                format!(
                    "O serviço de reuniões do Teams respondeu HTTP {}.",
                    status.as_u16()
                )
            };
            if let Some(code) = code.filter(|value| !value.trim().is_empty()) {
                message.push_str(&format!(" Código Teams: {code}."));
            }
            if let Some(detail) = detail {
                message.push_str(&format!(
                    " {}",
                    detail.chars().take(320).collect::<String>()
                ));
            }
            if let Some(request_id) = request_id.filter(|value| !value.trim().is_empty()) {
                message.push_str(&format!(" Request ID: {request_id}."));
            }
            return Err(AppError::new(
                if status.as_u16() == 403 {
                    "teams_forbidden"
                } else {
                    "meeting_create_failed"
                },
                message,
            ));
        }

        let meeting = body
            .get("value")
            .filter(|value| value.is_object())
            .ok_or_else(|| {
                AppError::new(
                    "meeting_response",
                    "O Teams não retornou os dados da reunião instantânea.",
                )
            })?;
        let join_url = meeting
            .pointer("/links/join")
            .or_else(|| meeting.get("meetingUrl"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .and_then(|value| validated_teams_join_url(&value))
            .ok_or_else(|| {
                AppError::new(
                    "meeting_url",
                    "O Teams criou a reunião, mas não retornou um link válido para entrar.",
                )
            })?;
        let meeting_code = find_meeting_text(meeting, &["joinMeetingId", "meetingCode"])
            .map(|value| value.replace(' ', ""));
        let passcode = find_meeting_text(meeting, &["passcode"]);
        let meeting_data = if let Some(code) = meeting_code {
            serde_json::json!({
                "meetingCode": code,
                "passcode": passcode,
                "meetingUrl": join_url,
            })
        } else {
            serde_json::json!({ "meetingUrl": join_url })
        };
        let now = chrono::Local::now();
        Ok(InstantMeeting {
            id: find_meeting_text(meeting, &["id", "meetingId"])
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            title: meeting
                .get("subject")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or(title)
                .to_owned(),
            starts_at: now.to_rfc3339(),
            ends_at: (now + chrono::Duration::hours(1)).to_rfc3339(),
            join_url,
            meeting_data,
            attendee_count: 0,
            attendee_list_loaded: false,
        })
    }

    pub(super) async fn meet_now_skype_token(
        &self,
        force_refresh: bool,
    ) -> Result<(String, String), AppError> {
        let aad_token = if force_refresh {
            self.auth
                .refresh_access_token(TEAMS_SPACES_RESOURCE, SPACES_AUTHZ_SCOPE)
                .await
        } else {
            self.auth
                .access_token(TEAMS_SPACES_RESOURCE, SPACES_AUTHZ_SCOPE)
                .await
        }
        .map_err(auth_app_error)?;
        let response = self
            .http
            .post(MEET_NOW_AUTHZ_URL)
            .bearer_auth(aad_token)
            .header(reqwest::header::CONTENT_LENGTH, "0")
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "meeting_authorization_unavailable",
                    "Não foi possível autorizar a criação de uma reunião no Teams.",
                )
            })?;
        if !response.status().is_success() {
            return Err(AppError::new(
                "meeting_authorization_failed",
                format!(
                    "A autorização do Teams respondeu HTTP {}.",
                    response.status().as_u16()
                ),
            ));
        }
        let body = response.json::<Value>().await.map_err(|_| {
            AppError::new(
                "meeting_authorization_invalid",
                "A Microsoft retornou uma resposta de autorização inválida.",
            )
        })?;
        let skype_token = body
            .pointer("/tokens/skypeToken")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "meeting_authorization_invalid",
                    "A Microsoft não retornou a autorização de reunião.",
                )
            })?
            .to_owned();
        let middle_tier = body
            .pointer("/regionGtms/middleTier")
            .and_then(Value::as_str)
            .and_then(validated_middle_tier_base)
            .unwrap_or_else(|| MEET_NOW_DEFAULT_MIDDLE_TIER.to_owned());
        Ok((skype_token, middle_tier))
    }

    pub(super) async fn request_meet_now(
        &self,
        middle_tier: &str,
        aad_token: &str,
        skype_token: &str,
        title: &str,
    ) -> Result<reqwest::Response, AppError> {
        self.http
            .post(format!(
                "{}/{MEET_NOW_PATH}",
                middle_tier.trim_end_matches('/')
            ))
            .bearer_auth(aad_token)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("x-ms-client-type", "TeamsV2Web")
            .header("x-ms-client-version", MEET_NOW_CLIENT_VERSION)
            .header("x-skypetoken", skype_token)
            .json(&json!({
                "meetingType": "MeetNow",
                "isStreamEnabled": false,
                "subject": title,
                "unhideChatThread": true,
            }))
            .send()
            .await
            .map_err(|_| {
                AppError::new(
                    "meeting_create_unavailable",
                    "Não foi possível conectar ao serviço de reuniões do Teams.",
                )
            })
    }

    /// Fetches a protected image referenced by a real Graph chat message.
    /// Tokens remain in Rust; only the validated image bytes and MIME type
    /// cross the local cache boundary.

    pub(super) async fn resolve_online_meeting(&self, join_url: &str) -> Result<String, AppError> {
        let url = url::Url::parse(join_url)
            .map_err(|_| AppError::new("meeting_url", "O link da reunião do Teams é inválido."))?;
        if url.scheme() != "https"
            || !matches!(
                url.host_str(),
                Some("teams.microsoft.com" | "teams.cloud.microsoft")
            )
            || url.port().is_some()
            || !url.path().starts_with("/l/meetup-join/")
        {
            return Err(AppError::new(
                "meeting_url",
                "O link da reunião do Teams é inválido.",
            ));
        }
        let mut query = Url::parse(&format!("{GRAPH_ROOT}/me/onlineMeetings"))
            .map_err(|_| AppError::new("graph_url", "O endereço Graph é inválido."))?;
        query
            .query_pairs_mut()
            .append_pair(
                "$filter",
                &format!("JoinWebUrl eq '{}'", join_url.replace('\'', "''")),
            )
            .append_pair("$select", "id,joinWebUrl")
            .append_pair("$top", "2");
        let page: ODataPage<Value> = self.get_json(query.as_str(), "OnlineMeetings.Read").await?;
        let matches = page
            .value
            .into_iter()
            .filter(|item| item.get("joinWebUrl").and_then(Value::as_str) == Some(join_url))
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err(AppError::new(
                "meeting_not_found",
                "O Graph não encontrou uma reunião única para este link.",
            ));
        }
        matches[0]
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                AppError::new(
                    "graph_response_invalid",
                    "O Graph retornou uma reunião incompleta.",
                )
            })
    }
}

pub(super) fn find_meeting_text(value: &Value, keys: &[&str]) -> Option<String> {
    if let Some(text) = keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    }) {
        return Some(text);
    }

    match value {
        Value::Object(fields) => fields
            .values()
            .find_map(|child| find_meeting_text(child, keys)),
        Value::Array(items) => items
            .iter()
            .find_map(|child| find_meeting_text(child, keys)),
        _ => None,
    }
}

pub(super) fn validated_middle_tier_base(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?;
    let trusted_host = host == "teams.cloud.microsoft"
        || host == "teams.microsoft.com"
        || host.ends_with(".teams.microsoft.com")
        || host == "teams.microsoft.us"
        || host.ends_with(".teams.microsoft.us");
    if url.scheme() != "https"
        || !trusted_host
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().starts_with("/api/mt/")
    {
        return None;
    }
    Some(format!(
        "https://{}{}",
        host,
        url.path().trim_end_matches('/')
    ))
}

pub(super) fn validated_teams_join_url(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    let trusted_host = matches!(
        url.host_str(),
        Some("teams.microsoft.com" | "teams.cloud.microsoft")
    );
    let trusted_path =
        url.path().starts_with("/l/meetup-join/") || url.path().starts_with("/meet/");
    (url.scheme() == "https"
        && trusted_host
        && trusted_path
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then(|| url.to_string())
}
