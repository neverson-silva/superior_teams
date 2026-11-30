use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::Deserialize;
use serde_json::json;
use session::{Method, Request};

use super::{GraphClient, graph_url};
use crate::{
    domain::user::{
        CurrentUserPresence, CurrentUserWorkLocation, PreferredAvailability, PresenceDuration,
        StatusMessageDuration,
    },
    errors::AppError,
};
use chatsvc::presence::{ForcedAvailability, ForcedKind, PresenceService};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphPresence {
    availability: String,
    activity: Option<String>,
    calendar_data: Option<GraphPresenceCalendarData>,
    status_message: Option<GraphPresenceStatusMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphPresenceCalendarData {
    is_out_of_office: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphPresenceStatusMessage {
    message: Option<GraphPresenceItemBody>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphPresenceItemBody {
    content_type: Option<String>,
    content: Option<String>,
}

impl GraphClient {
    pub async fn set_current_user_work_location(
        &self,
        location: CurrentUserWorkLocation,
        ends_at: Option<&str>,
    ) -> Result<(), AppError> {
        let location = match location {
            CurrentUserWorkLocation::Office => Some(chatsvc::presence::WorkLocationKind::Office),
            CurrentUserWorkLocation::Remote => Some(chatsvc::presence::WorkLocationKind::Remote),
            CurrentUserWorkLocation::Clear => None,
        };
        let location = location
            .map(|kind| {
                ends_at
                    .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
                    .map(|value| (kind, value.with_timezone(&Utc)))
                    .ok_or_else(|| {
                        AppError::new(
                            "teams_work_location",
                            "O horário de encerramento do local de trabalho é inválido.",
                        )
                    })
            })
            .transpose()?;
        let session = self.auth.session().await?;
        chatsvc::presence::PresenceService::new(&session)
            .set_work_location(location)
            .await
            .map_err(|_| {
                AppError::new(
                    "teams_work_location",
                    "O Teams não confirmou a alteração do local de trabalho.",
                )
            })
    }

    pub async fn set_user_preferred_presence(
        &self,
        user_id: &str,
        availability: PreferredAvailability,
        duration: PresenceDuration,
    ) -> Result<(), AppError> {
        if uuid::Uuid::parse_str(user_id).is_err() {
            return Err(AppError::new(
                "account_identity_missing",
                "A sessão ainda não identificou a conta atual.",
            ));
        }
        let (availability_value, activity_value) = match availability {
            PreferredAvailability::Available => ("Available", "Available"),
            PreferredAvailability::Busy => ("Busy", "Busy"),
            PreferredAvailability::DoNotDisturb => ("DoNotDisturb", "DoNotDisturb"),
            PreferredAvailability::BeRightBack => ("BeRightBack", "BeRightBack"),
            PreferredAvailability::Away => ("Away", "Away"),
            PreferredAvailability::Offline => ("Offline", "OffWork"),
        };
        let expiration = match duration {
            PresenceDuration::OneHour => "PT1H",
            PresenceDuration::FourHours => "PT4H",
            PresenceDuration::OneDay => "P1D",
        };
        let request = Request::with_body(
            Method::Post,
            graph_url(&["users", user_id, "presence", "setUserPreferredPresence"])?,
            json!({
                "availability": availability_value,
                "activity": activity_value,
                "expirationDuration": expiration,
            }),
        );
        let response = match self.request(request, "Presence.ReadWrite").await {
            Ok(response) => response,
            Err(error) if error.code == "graph_forbidden" => {
                return self
                    .set_user_preferred_presence_via_teams(availability, duration)
                    .await;
            }
            Err(error) => return Err(error),
        };
        if response.status != 200 {
            return Err(AppError::new(
                "graph_response",
                "O Microsoft Graph não confirmou a alteração do status.",
            ));
        }
        Ok(())
    }

    async fn set_user_preferred_presence_via_teams(
        &self,
        availability: PreferredAvailability,
        duration: PresenceDuration,
    ) -> Result<(), AppError> {
        let kind = match availability {
            PreferredAvailability::Available => ForcedKind::Available,
            PreferredAvailability::Busy => ForcedKind::Busy,
            PreferredAvailability::DoNotDisturb => ForcedKind::DoNotDisturb,
            PreferredAvailability::BeRightBack => ForcedKind::BeRightBack,
            PreferredAvailability::Away => ForcedKind::Away,
            PreferredAvailability::Offline => ForcedKind::Offline,
        };
        let expiration = Utc::now()
            + match duration {
                PresenceDuration::OneHour => ChronoDuration::hours(1),
                PresenceDuration::FourHours => ChronoDuration::hours(4),
                PresenceDuration::OneDay => ChronoDuration::days(1),
            };
        let forced = ForcedAvailability {
            kind,
            expires_at: Some(expiration),
        };
        let session = self.auth.session().await?;
        PresenceService::new(&session)
            .set_availability(Some(&forced))
            .await
            .map_err(|error| match error {
                chatsvc::Error::Session(session::Error::Api { status: 403, .. }) => AppError::new(
                    "teams_presence_forbidden",
                    "O Microsoft Graph e a sessão do Teams recusaram a alteração de presença.",
                ),
                chatsvc::Error::Session(error) => {
                    crate::infrastructure::security::auth_service::map_teams_session_error(error)
                }
                chatsvc::Error::AccessDenied => AppError::new(
                    "teams_presence_forbidden",
                    "A sessão do Teams não permitiu alterar a presença desta conta.",
                ),
                _ => AppError::new(
                    "teams_presence_update_failed",
                    "O Teams não confirmou a alteração do status.",
                ),
            })
    }

    pub async fn set_user_status_message(
        &self,
        user_id: &str,
        message: &str,
        duration: StatusMessageDuration,
    ) -> Result<(), AppError> {
        if uuid::Uuid::parse_str(user_id).is_err() {
            return Err(AppError::new(
                "account_identity_missing",
                "A sessão ainda não identificou a conta atual.",
            ));
        }
        let message = message.trim();
        if message.is_empty()
            || message.chars().count() > 280
            || message
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
        {
            return Err(AppError::new(
                "status_message_invalid",
                "Escreva uma mensagem de status com até 280 caracteres.",
            ));
        }
        let expires_at = Utc::now()
            + match duration {
                StatusMessageDuration::OneHour => ChronoDuration::hours(1),
                StatusMessageDuration::FourHours => ChronoDuration::hours(4),
                StatusMessageDuration::OneDay => ChronoDuration::days(1),
            };
        let request = Request::with_body(
            Method::Post,
            graph_url(&["users", user_id, "presence", "setStatusMessage"])?,
            json!({
                "statusMessage": {
                    "message": { "content": message, "contentType": "text" },
                    "expiryDateTime": {
                        "dateTime": expires_at.format("%Y-%m-%dT%H:%M:%S").to_string(),
                        "timeZone": "UTC",
                    },
                },
            }),
        );
        let response = self.request(request, "Presence.ReadWrite").await?;
        if response.status != 200 {
            return Err(AppError::new(
                "graph_response",
                "O Microsoft Graph não confirmou a mensagem de status.",
            ));
        }
        Ok(())
    }

    pub async fn current_user_presence(&self) -> Result<CurrentUserPresence, AppError> {
        let presence: GraphPresence = self
            .request_json(
                Request::get(graph_url(&["me", "presence"])?),
                "Presence.Read",
            )
            .await?;
        Ok(CurrentUserPresence {
            availability: presence.availability,
            activity: presence.activity,
            out_of_office: presence
                .calendar_data
                .and_then(|calendar| calendar.is_out_of_office)
                .unwrap_or(false),
            status_message: presence
                .status_message
                .and_then(|status| status.message)
                .filter(|message| {
                    message
                        .content_type
                        .as_deref()
                        .is_some_and(|content_type| content_type.eq_ignore_ascii_case("text"))
                })
                .and_then(|message| message.content)
                .filter(|content| !content.trim().is_empty()),
        })
    }

    /// Reads another user's live presence through the documented Graph API.
    /// Peer presence requires the delegated Presence.Read.All permission.
    pub async fn user_presence(&self, user_id: &str) -> Result<CurrentUserPresence, AppError> {
        if uuid::Uuid::parse_str(user_id).is_err() {
            return Err(AppError::new(
                "presence_user_id_invalid",
                "O identificador do participante não é válido para o Microsoft Graph.",
            ));
        }
        let presence: GraphPresence = self
            .request_json(
                Request::get(graph_url(&["users", user_id, "presence"])?),
                "Presence.Read.All",
            )
            .await?;
        Ok(CurrentUserPresence {
            availability: presence.availability,
            activity: presence.activity,
            out_of_office: presence
                .calendar_data
                .and_then(|calendar| calendar.is_out_of_office)
                .unwrap_or(false),
            status_message: None,
        })
    }

    /// Read the signed-in account's live status through the Teams presence
    /// service. The web Teams session has this scope even when Graph
    /// `Presence.Read` has not been granted to the tenant.
    pub async fn teams_user_presence(
        &self,
        user_id: &str,
    ) -> Result<CurrentUserPresence, AppError> {
        if uuid::Uuid::parse_str(user_id).is_err() {
            return Err(AppError::new(
                "account_identity_missing",
                "A sessão do Teams ainda não identificou a conta atual.",
            ));
        }
        let session = self.auth.session().await?;
        let users = [user_id.to_owned()];
        let mut presence = chatsvc::PresenceLookup::new(&session)
            .presences(&users)
            .await
            .map_err(|_| {
                AppError::new(
                    "teams_presence_lookup",
                    "Não foi possível consultar o status pela sessão do Teams.",
                )
            })?
            .into_iter()
            .find(|presence| presence.user_id.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| {
                AppError::new(
                    "teams_presence_lookup",
                    "O Teams não retornou o status da conta atual.",
                )
            })?;
        Ok(CurrentUserPresence {
            availability: std::mem::take(&mut presence.availability),
            activity: presence.activity,
            out_of_office: presence.out_of_office,
            status_message: None,
        })
    }
}
