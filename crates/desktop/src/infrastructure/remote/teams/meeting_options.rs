use crate::{
    auth::AuthService,
    domain::meeting::MeetingOptions,
    errors::AppError,
    infrastructure::remote::{meeting_protocol::MeetingTarget, teams::AuthzRegionCache},
};
use serde_json::{Value, json};

const SPACES_RESOURCE: &str = "https://api.spaces.skype.com";
const SPACES_SCOPE: &str = "user_impersonation";
const AUTO_ADMITTED: &str = "AutoAdmittedUsers";
const PRESENTER: &str = "PresenterOption";
const RESTRICTIONS: &str = "AttendeeRestrictions";
const MEETING_CHAT: &str = "AllowMeetingChat";
const REACTIONS: &str = "AllowTeamsMeetingReactions";
const AUTO_RECORD: &str = "AutoRecordAndTranscribeMode";

#[derive(Clone)]
struct OptionWrite {
    name: &'static str,
    kind: &'static str,
    value: Value,
}

pub(crate) struct MeetingOptionsService;

impl MeetingOptionsService {
    pub(crate) async fn fetch(
        auth: &AuthService,
        authz_cache: &AuthzRegionCache,
        target: &MeetingTarget,
    ) -> Result<MeetingOptions, AppError> {
        let coordinates = target_coordinates(target)?;
        let authz = authz_cache.get(auth).await.map_err(|_| {
            AppError::new(
                "meeting_options_auth",
                "A reunião não autorizou a leitura das opções.",
            )
        })?;
        let url = format!(
            "https://teams.microsoft.com/api/mt/{region}//beta/meetings/v1/options/{coordinates}/0?monarch=true",
            region = authz.mt_region,
        );
        let response = crate::infrastructure::remote::shared_http_client()
            .get(url)
            .bearer_auth(
                auth.access_token(SPACES_RESOURCE, SPACES_SCOPE)
                    .await
                    .map_err(|error| AppError::new("meeting_options_auth", error.message))?,
            )
            .header("Origin", "https://teams.microsoft.com")
            .header("X-Ms-Migration", "True")
            .header("x-ms-client-caller", "meeting-options-dialog")
            .header("X-MS-Request-Id", uuid::Uuid::new_v4().to_string())
            .send()
            .await
            .map_err(|error| AppError::new("meeting_options_network", error.to_string()))?;
        parse_options_response(response).await
    }

    pub(crate) async fn save(
        auth: &AuthService,
        authz_cache: &AuthzRegionCache,
        target: &MeetingTarget,
        edited: MeetingOptions,
    ) -> Result<MeetingOptions, AppError> {
        let current = Self::fetch(auth, authz_cache, target).await?;
        let writes = option_changes(&current, &edited);
        if writes.is_empty() {
            return Ok(current);
        }
        let coordinates = target_coordinates(target)?;
        let authz = authz_cache.get(auth).await.map_err(|_| {
            AppError::new(
                "meeting_options_auth",
                "A reunião não autorizou a gravação das opções.",
            )
        })?;
        let token = auth
            .access_token(SPACES_RESOURCE, SPACES_SCOPE)
            .await
            .map_err(|error| AppError::new("meeting_options_auth", error.message))?;
        let url = format!(
            "https://teams.cloud.microsoft/api/mt/{region}/beta/meetings/v1/options/{coordinates}/0/0?monarch=true",
            region = authz.mt_region,
        );
        for change in writes {
            let response = crate::infrastructure::remote::shared_http_client()
                .post(&url)
                .bearer_auth(&token)
                .header("Origin", "https://teams.microsoft.com")
                .header("X-Ms-Migration", "True")
                .header("x-ms-client-caller", "meeting-options-dialog")
                .header("X-MS-Request-Id", uuid::Uuid::new_v4().to_string())
                .header("x-ms-test-user", "False")
                .json(&json!({
                    "options": [{
                        "name": change.name,
                        "type": change.kind,
                        "currentValue": change.value,
                        "isRecommended": null,
                    }]
                }))
                .send()
                .await
                .map_err(|error| AppError::new("meeting_options_network", error.to_string()))?;
            let status = response.status();
            let body = response
                .json::<Value>()
                .await
                .map_err(|error| AppError::new("meeting_options_response", error.to_string()))?;
            if !status.is_success() || write_failed(&body) {
                return Err(AppError::new(
                    "meeting_options_write",
                    format!(
                        "A reunião recusou a alteração de {} (HTTP {}).",
                        change.name,
                        status.as_u16()
                    ),
                ));
            }
        }
        Self::fetch(auth, authz_cache, target).await
    }
}

async fn parse_options_response(response: reqwest::Response) -> Result<MeetingOptions, AppError> {
    let status = response.status();
    if !status.is_success() {
        return Err(AppError::new(
            "meeting_options_read",
            format!(
                "A reunião recusou a leitura das opções (HTTP {}).",
                status.as_u16()
            ),
        ));
    }
    let body = response
        .json::<Value>()
        .await
        .map_err(|error| AppError::new("meeting_options_response", error.to_string()))?;
    let options = body
        .get("options")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::new(
                "meeting_options_response",
                "A resposta não trouxe opções da reunião.",
            )
        })?;
    let current = |name: &str| {
        options
            .iter()
            .find(|option| option.get("name").and_then(Value::as_str) == Some(name))
            .map(|option| &option["currentValue"])
    };
    let text = |name: &str| current(name).and_then(Value::as_str).map(str::to_owned);
    let flag = |name: &str| {
        current(name).and_then(|value| {
            value
                .as_bool()
                .or_else(|| value.as_str().map(|text| text.eq_ignore_ascii_case("true")))
        })
    };
    let restrictions = text(RESTRICTIONS).unwrap_or_default();
    let record_mode = text(AUTO_RECORD).unwrap_or_else(|| "Off".to_owned());
    Ok(MeetingOptions {
        bypass_lobby: required_text(text(AUTO_ADMITTED), "AutoAdmittedUsers")?,
        presenters: required_text(text(PRESENTER), "PresenterOption")?,
        attendee_mic: !restrictions.contains("DisableAudio") && !restrictions.contains("DisableAv"),
        attendee_camera: !restrictions.contains("DisableVideo")
            && !restrictions.contains("DisableAv"),
        meeting_chat: required_text(text(MEETING_CHAT), "AllowMeetingChat")?,
        reactions: flag(REACTIONS).unwrap_or(true),
        record_automatically: record_mode == "AutoRecordingAndTranscription",
    })
}

fn required_text(value: Option<String>, name: &str) -> Result<String, AppError> {
    value.filter(|value| !value.is_empty()).ok_or_else(|| {
        AppError::new(
            "meeting_options_response",
            format!("A resposta não incluiu a opção {name}."),
        )
    })
}

fn option_changes(before: &MeetingOptions, after: &MeetingOptions) -> Vec<OptionWrite> {
    let mut writes = Vec::new();
    for (name, old, new) in [
        (
            AUTO_ADMITTED,
            before.bypass_lobby.as_str(),
            after.bypass_lobby.as_str(),
        ),
        (
            PRESENTER,
            before.presenters.as_str(),
            after.presenters.as_str(),
        ),
        (
            MEETING_CHAT,
            before.meeting_chat.as_str(),
            after.meeting_chat.as_str(),
        ),
    ] {
        if old != new {
            writes.push(OptionWrite {
                name,
                kind: "List",
                value: json!(new),
            });
        }
    }
    if before.record_automatically != after.record_automatically {
        writes.push(OptionWrite {
            name: AUTO_RECORD,
            kind: "List",
            value: json!(if after.record_automatically {
                "AutoRecordingAndTranscription"
            } else {
                "Off"
            }),
        });
    }
    if before.reactions != after.reactions {
        writes.push(OptionWrite {
            name: REACTIONS,
            kind: "Boolean",
            value: json!(after.reactions),
        });
    }
    if (before.attendee_mic, before.attendee_camera) != (after.attendee_mic, after.attendee_camera)
    {
        let mut restrictions = Vec::new();
        if !after.attendee_mic {
            restrictions.push("DisableAudio");
        }
        if !after.attendee_camera {
            restrictions.push("DisableVideo");
        }
        writes.push(OptionWrite {
            name: RESTRICTIONS,
            kind: "BitMask",
            value: json!(if restrictions.is_empty() {
                "UnRestricted".to_owned()
            } else {
                restrictions.join(",")
            }),
        });
    }
    writes
}

fn write_failed(body: &Value) -> bool {
    body.get("success").and_then(Value::as_bool) == Some(false)
        || body
            .get("options")
            .and_then(Value::as_array)
            .is_some_and(|options| {
                options
                    .iter()
                    .any(|option| option.get("success").and_then(Value::as_bool) == Some(false))
            })
}

fn target_coordinates(target: &MeetingTarget) -> Result<String, AppError> {
    let (Some(tenant), Some(organizer), Some(thread)) = (
        target.tenant_id.as_deref(),
        target.organizer_id.as_deref(),
        target.thread_id.as_deref(),
    ) else {
        return Err(AppError::new(
            "meeting_options_unavailable",
            "As opções só estão disponíveis em reuniões com organizador e conversa identificados.",
        ));
    };
    if [tenant, organizer, thread]
        .into_iter()
        .any(|value| value.is_empty() || value.len() > 512 || value.chars().any(char::is_control))
    {
        return Err(AppError::new(
            "meeting_options_unavailable",
            "Os dados necessários para ler as opções da reunião são inválidos.",
        ));
    }
    Ok([tenant, organizer, thread]
        .into_iter()
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/"))
}

fn encode_segment(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}
