use super::*;
use crate::{domain::teams::ChannelNotifications, startup_trace::TraceHttpRequest as _};

const CHANNEL_NOTIFICATIONS_RESOURCE: &str = "https://uis.teams.microsoft.com";
const CHANNEL_NOTIFICATIONS_SCOPE: &str = "user_impersonation";
const CHANNEL_NOTIFICATIONS_PROPERTY: &str = "channelNotificationSettings";

impl StartupData {
    async fn channel_notifications_region(&self) -> Result<String, AppError> {
        let snapshot = self.authz_cache.get(&self.auth).await.map_err(|_| {
            AppError::new(
                "channel_notifications_region",
                "Não foi possível identificar a região da conta Teams.",
            )
        })?;
        let region = snapshot.mt_region;
        if region.is_empty()
            || region.len() > 24
            || !region
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(AppError::new(
                "channel_notifications_region",
                "A região da conta Teams retornou um formato inválido.",
            ));
        }
        Ok(region)
    }
}

impl StartupData {
    /// Reads per-channel notification levels from Teams' notification settings service.
    pub async fn channel_notifications(
        &self,
        channel_ids: &[String],
    ) -> Result<HashMap<String, ChannelNotifications>, AppError> {
        let mut result = HashMap::new();
        if channel_ids.is_empty() {
            return Ok(result);
        }
        let region = self.channel_notifications_region().await?;
        let url = format!(
            "https://teams.cloud.microsoft/api/nss/{region}/v1/me/notificationSettings/channels/batch"
        );
        let token = self
            .auth
            .access_token(CHANNEL_NOTIFICATIONS_RESOURCE, CHANNEL_NOTIFICATIONS_SCOPE)
            .await
            .map_err(auth_app_error)?;
        for batch in channel_ids.chunks(100) {
            let response = self
                .http
                .post(&url)
                .bearer_auth(&token)
                .header("Accept", "application/json")
                .json(&json!({ "channelIds": batch }))
                .send_traced()
                .await
                .map_err(|_| {
                    AppError::new(
                        "channel_notifications_unavailable",
                        "Não foi possível carregar as notificações dos canais.",
                    )
                })?;
            if !response.status().is_success() {
                return Err(AppError::new(
                    "channel_notifications_unavailable",
                    format!(
                        "O Teams respondeu HTTP {} ao carregar notificações dos canais.",
                        response.status().as_u16()
                    ),
                ));
            }
            let body: Value = response.json().await.map_err(|_| {
                AppError::new(
                    "channel_notifications_invalid",
                    "A resposta de notificações dos canais não pôde ser lida.",
                )
            })?;
            result.extend(parse_channel_notification_batch(&body));
        }
        Ok(result)
    }

    /// Saves channel notification preferences to the Teams conversation service.
    pub async fn set_channel_notifications(
        &self,
        channel_id: &str,
        notifications: ChannelNotifications,
    ) -> Result<(), AppError> {
        super::channel_files::validate_graph_identifier(channel_id)?;
        let region = self.channel_notifications_region().await?;
        let token = self
            .auth
            .access_token(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let settings = channel_notification_property(notifications);
        let url = format!(
            "https://teams.cloud.microsoft/api/chatsvc/{region}/v1/users/ME/conversations/{}/properties?name={CHANNEL_NOTIFICATIONS_PROPERTY}",
            super::catalog_mapping::urlencoding_segment(channel_id)
        );
        let response = self
            .http
            .put(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .json(&json!({ CHANNEL_NOTIFICATIONS_PROPERTY: settings.to_string() }))
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "channel_notifications_unavailable",
                    "Não foi possível salvar as notificações do canal.",
                )
            })?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(AppError::new(
                if response.status().as_u16() == 403 {
                    "channel_notifications_forbidden"
                } else {
                    "channel_notifications_unavailable"
                },
                format!(
                    "O Teams respondeu HTTP {} ao salvar as notificações do canal.",
                    response.status().as_u16()
                ),
            ))
        }
    }
}

fn parse_channel_notification_batch(value: &Value) -> HashMap<String, ChannelNotifications> {
    value
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row.get("channelId")?.as_str()?.to_owned();
            let settings = row.get("settings")?.as_object()?;
            let level = match settings.get("allNewPosts")?.as_str()? {
                "BannerAndFeed" => "bannerAndFeed",
                "Feed" => "feed",
                _ => "off",
            };
            Some((
                id,
                ChannelNotifications {
                    level: level.to_owned(),
                    include_replies: settings
                        .get("includeReplies")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                },
            ))
        })
        .collect()
}

fn channel_notification_property(notifications: ChannelNotifications) -> Value {
    let mut settings = match notifications.level.as_str() {
        "bannerAndFeed" => json!({"allNewPosts":"On", "dskNotif":"On"}),
        "feed" => json!({"allNewPosts":"On", "dskNotif":"Off"}),
        _ => json!({"allNewPosts":"Off", "dskNotif":"Off"}),
    };
    settings["includeReplies"] =
        json!(notifications.include_replies && notifications.level != "off");
    settings
}
