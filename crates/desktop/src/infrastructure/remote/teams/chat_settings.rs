use super::*;
use crate::startup_trace::TraceHttpRequest as _;
use serde_json::Map;

const CHAT_LIST_SETTINGS_URL: &str =
    "https://teams.cloud.microsoft/api/chatsvc/emea/v1/users/ME/properties";
const CHAT_LIST_SETTINGS_KEY: &str = "simpleCollabUserSettings";
const CHAT_LIST_SETTINGS_ID: &str = "simpleCollabUserSettingsId";
const SHOW_MUTED_CHATS_FIELD: &str = "hasUserEnabledMutedChatSection";
const SHOW_MEETING_CHATS_FIELD: &str = "hasUserEnabledMeetingChatSection";

impl StartupData {
    pub async fn load_chat_list_section_visibility(
        &self,
    ) -> Result<crate::domain::chat_section::ChatListSectionVisibility, AppError> {
        let properties = self.load_chat_user_properties().await?;
        let settings = chat_list_settings_fields(&properties);
        Ok(crate::domain::chat_section::ChatListSectionVisibility {
            muted: settings
                .get(SHOW_MUTED_CHATS_FIELD)
                .and_then(Value::as_bool),
            meeting: settings
                .get(SHOW_MEETING_CHATS_FIELD)
                .and_then(Value::as_bool),
        })
    }

    pub async fn save_chat_list_section_visibility(
        &self,
        show_muted_chats: bool,
        show_meeting_chats: bool,
    ) -> Result<(), AppError> {
        let properties = self.load_chat_user_properties().await?;
        let mut settings = chat_list_settings_fields(&properties);
        settings
            .entry("id".to_owned())
            .or_insert_with(|| Value::String(CHAT_LIST_SETTINGS_ID.to_owned()));
        settings.insert(
            SHOW_MUTED_CHATS_FIELD.to_owned(),
            Value::Bool(show_muted_chats),
        );
        settings.insert(
            SHOW_MEETING_CHATS_FIELD.to_owned(),
            Value::Bool(show_meeting_chats),
        );

        let mut url = Url::parse(CHAT_LIST_SETTINGS_URL)
            .map_err(|_| AppError::new("teams_settings_url", "O endereço do Teams é inválido."))?;
        url.query_pairs_mut()
            .append_pair("name", CHAT_LIST_SETTINGS_KEY);
        let body = json!({
            CHAT_LIST_SETTINGS_KEY: Value::String(Value::Object(settings).to_string()),
        });
        let response = self
            .http
            .put(url)
            .bearer_auth(self.chat_settings_token().await?)
            .json(&body)
            .send_traced()
            .await
            .map_err(|_| chat_settings_unavailable())?;
        if !response.status().is_success() {
            self.auth.note_unrecovered_auth_status(response.status());
            return Err(chat_settings_unavailable());
        }
        Ok(())
    }

    async fn load_chat_user_properties(&self) -> Result<Value, AppError> {
        let response = self
            .http
            .get(CHAT_LIST_SETTINGS_URL)
            .bearer_auth(self.chat_settings_token().await?)
            .send_traced()
            .await
            .map_err(|_| chat_settings_unavailable())?;
        if !response.status().is_success() {
            self.auth.note_unrecovered_auth_status(response.status());
            return Err(chat_settings_unavailable());
        }
        let properties = response
            .json::<Value>()
            .await
            .map_err(|_| chat_settings_unavailable())?;
        if !properties.is_object() {
            return Err(chat_settings_unavailable());
        }
        Ok(properties)
    }

    async fn chat_settings_token(&self) -> Result<String, AppError> {
        self.auth
            .access_token(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)
            .await
            .map_err(auth_app_error)
    }
}

fn chat_list_settings_fields(properties: &Value) -> Map<String, Value> {
    match properties.get(CHAT_LIST_SETTINGS_KEY) {
        Some(Value::Object(fields)) => fields.clone(),
        Some(Value::String(serialized)) => serde_json::from_str(serialized).unwrap_or_default(),
        _ => Map::new(),
    }
}

fn chat_settings_unavailable() -> AppError {
    AppError::new(
        "teams_chat_settings_unavailable",
        "Não foi possível sincronizar as preferências da lista de conversas com o Teams.",
    )
}
