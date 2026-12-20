#[derive(Clone, Debug)]
pub struct AppError {
    pub code: String,
    pub message: String,
}

impl AppError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// Stable, locale-neutral payload for errors that are shown by QML.
    /// Keep `message` for logs and diagnostics; never send it to user-facing UI.
    pub fn ui_issue_json(&self) -> String {
        ui_issue_json(&self.code)
    }
}

/// Serialize a backend error code as a small UI contract. QML resolves `key`
/// against the currently selected locale, so this bridge needs no language
/// header and the backend remains independent of presentation language.
pub fn ui_issue_json(code: &str) -> String {
    let key = match code {
        "auth_required" => "errors.auth_required",
        "auth_cancelled"
        | "auth_authorization_rejected"
        | "auth_callback_denied"
        | "auth_callback_invalid"
        | "auth_callback_state"
        | "auth_callback_state_mismatch"
        | "auth_callback_code_missing" => "errors.auth_cancelled",
        "auth_browser_unavailable" | "auth_callback_unavailable" => {
            "startup.errors.browser_unavailable"
        }
        "auth_timeout" | "auth_callback_expired" => "errors.auth_timeout",
        "auth_status_timeout" => "errors.auth_status_timeout",
        "auth_session_expired"
        | "auth_token_rejected"
        | "auth_token_refresh_rejected"
        | "auth_refresh_token_missing" => "errors.auth_session_expired",
        "auth_session_renewal" | "auth_token_refresh" => "errors.auth_session_renewal",
        "auth_exchange_unavailable"
        | "auth_exchange"
        | "auth_network"
        | "auth_exchange_invalid"
        | "auth_exchange_rejected"
        | "auth_callback_response_failed"
        | "auth_token_endpoint_unavailable"
        | "auth_token_response_invalid"
        | "auth_access_token_missing"
        | "auth_callback_unexpected"
        | "auth_in_progress" => "errors.auth_exchange_unavailable",
        "auth_token_rate_limited" | "microsoft_throttled" | "microsoft_unavailable" => {
            "errors.microsoft_request_failed"
        }
        "local_account_read_timeout" => "errors.local_account_read_timeout",
        "local_account_clear_timeout" => "errors.local_account_clear_timeout",
        "local_profile_read_timeout" => "errors.local_profile_read_timeout",
        "local_store" | "local_account_clear" | "auth_credential_store" => "errors.local_store",
        "auth_access_blocked" => "errors.auth_access_blocked",
        "graph_forbidden" => "errors.graph_forbidden",
        "teams_forbidden" => "errors.teams_forbidden",
        "graph_url" => "errors.graph_url",
        "graph_request"
        | "graph_http"
        | "graph_decode"
        | "graph_error"
        | "graph_request_failed"
        | "graph_response"
        | "graph_response_invalid" => "errors.graph_request",
        "graph_scope_unavailable" => "errors.graph_forbidden",
        "graph_connection" => "errors.connection_lost",
        "teams_network_blocked" => "errors.teams_forbidden",
        "composer_gif_disabled" => "message-composer.gifSearchBlocked",
        "composer_gif_search_failed" => "errors.microsoft_request_failed",
        "composer_media_response_invalid" | "composer_media_search_failed" => {
            "message-composer.mediaSearchFailed"
        }
        "organization_custom_emoji_forbidden" => "message-composer.organizationEmojiPermission",
        "organization_custom_emoji_response_invalid" => "message-composer.organizationEmojiFailed",
        "chat_topic_cache_update_failed" => "errors.message_cache_update_failed",
        "microsoft_request_failed" => "errors.microsoft_request_failed",
        "chat_not_found" => "errors.chat_not_found",
        "empty_message" => "errors.empty_message",
        "meeting_inactive" => "errors.meeting_inactive",
        "meeting_not_found" => "errors.meeting_not_found",
        "meeting_camera_open" => "errors.meeting_camera_open",
        "meeting_camera" | "meeting_camera_start" => "errors.meeting_camera_start",
        "meeting_microphone" | "meeting_mute" => "errors.meeting_microphone_start",
        "meeting_microphone_device" => "errors.meeting_microphone_device",
        "meeting_request"
        | "meeting_identity"
        | "meeting_relay_auth"
        | "meeting_signaling_auth"
        | "meeting_http"
        | "meeting_audio_track"
        | "meeting_camera_track"
        | "meeting_video_receiver"
        | "meeting_share_track"
        | "meeting_data_channel"
        | "meeting_offer"
        | "meeting_transport"
        | "meeting_signaling_closed"
        | "meeting_join_timeout"
        | "meeting_answer"
        | "meeting_relay"
        | "meeting_protocol"
        | "meeting_signaling"
        | "meeting_trouter" => "errors.meeting_request",
        "search_filter_invalid" => "errors.search_filter_invalid",
        "message_sync_stopped" => "errors.message_sync_stopped",
        "connection_lost" => "errors.connection_lost",
        "chat_list_busy" => "errors.chat_list_busy",
        "unread_state_partial" => "errors.unread_state_partial",
        "message_cache_update_failed" => "errors.message_cache_update_failed",
        _ => fallback_issue_key(code),
    };
    serde_json::json!({"key": key}).to_string()
}

pub fn ui_issue_json_retryable(code: &str) -> String {
    let issue = serde_json::from_str::<serde_json::Value>(&ui_issue_json(code))
        .unwrap_or_else(|_| serde_json::json!({"key": "errors.generic"}));
    let key = issue
        .get("key")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("errors.generic");
    serde_json::json!({"key": key, "retryable": true}).to_string()
}

/// Group the remaining domain error codes under an appropriate localized UI
/// message. Detailed code and diagnostics remain available in Rust logs.
fn fallback_issue_key(code: &str) -> &'static str {
    if code.ends_with("timeout") || code.starts_with("connection_") {
        "errors.connection_lost"
    } else if code.starts_with("auth_") {
        "errors.auth_exchange_unavailable"
    } else if code.starts_with("graph_") {
        "errors.graph_request"
    } else if code.starts_with("teams_sections_") {
        if code.ends_with("forbidden") {
            "errors.teams_forbidden"
        } else {
            "errors.graph_request"
        }
    } else if code.starts_with("teams_") || code.starts_with("microsoft_") {
        "errors.microsoft_request_failed"
    } else if code.starts_with("local_") {
        "errors.local_store"
    } else if code.starts_with("search_") {
        "errors.search_filter_invalid"
    } else if code.starts_with("meeting_") {
        "errors.meeting_request"
    } else if code.starts_with("calendar_") {
        if code.ends_with("timeout") {
            "errors.connection_lost"
        } else {
            "errors.generic"
        }
    } else if code.starts_with("chat_") || code.starts_with("message_") {
        "errors.generic"
    } else {
        "errors.generic"
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AppError {}
