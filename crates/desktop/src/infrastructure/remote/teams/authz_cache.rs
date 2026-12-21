//! Centralized, cross-platform cache for `POST /api/authsvc/v1.0/authz`.
//!
//! Replaces redundant `authz` calls across Trouter, calling, Meet Now, and
//! Teams media downloads with a single cached `AuthzSnapshot` holding the
//! Skype token and regional service URLs (`regionGtms`).

use crate::startup_trace::TraceHttpRequest as _;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::auth::AuthService;
use crate::domain::account::{
    AccountKind, COMMERCIAL_AUTHZ_URL, COMMERCIAL_ORIGIN, CONSUMER_AUTHZ_URL, CONSUMER_ORIGIN,
};

pub const DEFAULT_AUTHZ_URL: &str = COMMERCIAL_AUTHZ_URL;
const SPACES_RESOURCE: &str = "https://api.spaces.skype.com";
const SPACES_SCOPE: &str = "authorization.readwrite";
const DEFAULT_TTL: Duration = Duration::from_secs(45 * 60);
const EXPIRY_MARGIN: Duration = Duration::from_secs(120);
const MIN_TTL: Duration = Duration::from_secs(30);
const TROUTER_DOMAINS: &[&str] = &[
    ".trouter.teams.microsoft.com",
    ".trouter.skype.com",
    ".trouter.io",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthzSnapshot {
    pub skype_token: String,
    pub calling_trouter_host: Option<String>,
    pub middle_tier_url: Option<String>,
    pub chat_service_url: Option<String>,
    pub chat_service_aggregator_url: Option<String>,
    pub registrar_url: Option<String>,
    pub mt_region: String,
    pub expires_at: Instant,
}

impl AuthzSnapshot {
    pub fn is_valid(&self, now: Instant) -> bool {
        now < self.expires_at
    }
}

#[derive(Clone)]
pub struct AuthzRegionCache {
    authz_url_override: Option<String>,
    http: reqwest::Client,
    slot: Arc<tokio::sync::Mutex<Option<AuthzSnapshot>>>,
}

impl Default for AuthzRegionCache {
    fn default() -> Self {
        Self::new()
    }
}

impl AuthzRegionCache {
    pub fn new() -> Self {
        Self {
            authz_url_override: None,
            http: crate::infrastructure::remote::shared_http_client(),
            slot: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    pub fn with_url(authz_url: impl Into<String>) -> Self {
        Self {
            authz_url_override: Some(authz_url.into()),
            http: crate::infrastructure::remote::shared_http_client(),
            slot: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    fn endpoint_for(&self, kind: AccountKind) -> (&str, &'static str, bool) {
        if let Some(override_url) = self.authz_url_override.as_deref() {
            return (
                override_url,
                match kind {
                    AccountKind::WorkOrSchool => COMMERCIAL_ORIGIN,
                    AccountKind::Personal => CONSUMER_ORIGIN,
                },
                kind == AccountKind::WorkOrSchool,
            );
        }
        match kind {
            AccountKind::WorkOrSchool => (COMMERCIAL_AUTHZ_URL, COMMERCIAL_ORIGIN, true),
            AccountKind::Personal => (CONSUMER_AUTHZ_URL, CONSUMER_ORIGIN, false),
        }
    }

    pub async fn clear(&self) {
        *self.slot.lock().await = None;
    }

    pub async fn cached(&self) -> Option<AuthzSnapshot> {
        let now = Instant::now();
        self.slot
            .lock()
            .await
            .as_ref()
            .filter(|snap| snap.is_valid(now))
            .cloned()
    }

    pub async fn get(&self, auth: &AuthService) -> Result<AuthzSnapshot, String> {
        if let Some(snap) = self.cached().await {
            return Ok(snap);
        }
        self.refresh(auth).await
    }

    pub async fn refresh(&self, auth: &AuthService) -> Result<AuthzSnapshot, String> {
        let mut guard = self.slot.lock().await;
        let now = Instant::now();
        if let Some(existing) = guard.as_ref().filter(|snap| snap.is_valid(now)) {
            return Ok(existing.clone());
        }
        let kind = auth.account_kind();
        let token = auth
            .access_token(SPACES_RESOURCE, SPACES_SCOPE)
            .await
            .map_err(|error| format!("access_token:{}", error.code))?;
        let snapshot = match self.fetch_with_bearer(&token, kind).await {
            Ok(snapshot) => snapshot,
            Err(AuthzFetchError::Challenge { status, claims }) => {
                let refreshed = auth
                    .refresh_access_token_with_claims(
                        SPACES_RESOURCE,
                        SPACES_SCOPE,
                        claims.as_deref(),
                    )
                    .await
                    .map_err(|error| format!("access_token:{}", error.code))?;
                match self.fetch_with_bearer(&refreshed, kind).await {
                    Ok(snapshot) => snapshot,
                    Err(AuthzFetchError::Challenge {
                        status: retry_status,
                        ..
                    }) => {
                        auth.note_unrecovered_auth_status(retry_status);
                        return Err(format!("authz_http:{}", retry_status.as_u16()));
                    }
                    Err(AuthzFetchError::Other(err)) => {
                        let _ = status;
                        return Err(err);
                    }
                }
            }
            Err(AuthzFetchError::Other(err)) => return Err(err),
        };
        *guard = Some(snapshot.clone());
        Ok(snapshot)
    }

    pub async fn force_refresh(&self, auth: &AuthService) -> Result<AuthzSnapshot, String> {
        let mut guard = self.slot.lock().await;
        *guard = None;
        let kind = auth.account_kind();
        let token = auth
            .refresh_access_token(SPACES_RESOURCE, SPACES_SCOPE)
            .await
            .map_err(|error| format!("access_token:{}", error.code))?;
        let snapshot = self
            .fetch_with_bearer(&token, kind)
            .await
            .map_err(|err| match err {
                AuthzFetchError::Challenge { status, .. } => {
                    auth.note_unrecovered_auth_status(status);
                    format!("authz_http:{}", status.as_u16())
                }
                AuthzFetchError::Other(msg) => msg,
            })?;
        *guard = Some(snapshot.clone());
        Ok(snapshot)
    }

    async fn fetch_with_bearer(
        &self,
        bearer_token: &str,
        kind: AccountKind,
    ) -> Result<AuthzSnapshot, AuthzFetchError> {
        let (authz_url, origin, include_migration_header) = self.endpoint_for(kind);
        let mut request = self
            .http
            .post(authz_url)
            .bearer_auth(bearer_token)
            .header("Origin", origin)
            // The Teams authz endpoint rejects an empty POST without an
            // explicit body length (HTTP 411). Keep the request body empty,
            // but make its zero length unambiguous to HTTP/1 intermediaries.
            .header(reqwest::header::CONTENT_LENGTH, "0")
            .body(Vec::new());
        if include_migration_header {
            request = request.header("X-MS-Migration", "True");
        }
        let response = request
            .send_traced()
            .await
            .map_err(|_| AuthzFetchError::Other(String::from("authz_transport")))?;
        let status = response.status();
        if !status.is_success() {
            let claims = crate::auth::parse_www_authenticate_claims(response.headers());
            if status == reqwest::StatusCode::UNAUTHORIZED
                || (status == reqwest::StatusCode::FORBIDDEN && claims.is_some())
            {
                return Err(AuthzFetchError::Challenge { status, claims });
            }
            return Err(AuthzFetchError::Other(format!(
                "authz_http:{}",
                status.as_u16()
            )));
        }
        let body: Value = response
            .json()
            .await
            .map_err(|_| AuthzFetchError::Other(String::from("authz_invalid_json")))?;
        parse_authz_response(&body, Instant::now()).map_err(AuthzFetchError::Other)
    }
}

#[derive(Debug)]
enum AuthzFetchError {
    Challenge {
        status: reqwest::StatusCode,
        claims: Option<String>,
    },
    Other(String),
}

pub fn parse_authz_response(body: &Value, now: Instant) -> Result<AuthzSnapshot, String> {
    let skype_token = body
        .pointer("/tokens/skypeToken")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let expires_in_secs = body
        .pointer("/tokens/expiresIn")
        .and_then(Value::as_u64)
        .or_else(|| body.get("expiresIn").and_then(Value::as_u64));
    let ttl = expires_in_secs
        .map(|secs| {
            Duration::from_secs(secs)
                .saturating_sub(EXPIRY_MARGIN)
                .max(MIN_TTL)
        })
        .unwrap_or(DEFAULT_TTL);

    let calling_trouter_host = body
        .pointer("/regionGtms/calling_trouterUrl")
        .and_then(Value::as_str)
        .and_then(|raw| url::Url::parse(raw).ok())
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
        .filter(|host| is_valid_trouter_host(host));

    let middle_tier_url = body
        .pointer("/regionGtms/middleTier")
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty());

    let chat_service_url = body
        .pointer("/regionGtms/chatService")
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty());

    let chat_service_aggregator_url = body
        .pointer("/regionGtms/chatServiceAggregator")
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty());

    let registrar_url = body
        .pointer("/regionGtms/calling_registrarUrl")
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty());

    let mt_region = middle_tier_url
        .as_deref()
        .and_then(extract_mt_region)
        .unwrap_or_else(|| "emea".to_owned());

    Ok(AuthzSnapshot {
        skype_token,
        calling_trouter_host,
        middle_tier_url,
        chat_service_url,
        chat_service_aggregator_url,
        registrar_url,
        mt_region,
        expires_at: now + ttl,
    })
}

fn extract_mt_region(middle_tier_url: &str) -> Option<String> {
    let parsed = url::Url::parse(middle_tier_url).ok()?;
    let segments: Vec<&str> = parsed.path_segments()?.collect();
    // Handles `.../api/mt/{region}` or `.../mt/{region}`
    for window in segments.windows(2) {
        if window[0] == "mt" && !window[1].is_empty() {
            return Some(window[1].to_owned());
        }
    }
    None
}

pub fn is_valid_trouter_host(host: &str) -> bool {
    TROUTER_DOMAINS
        .iter()
        .any(|domain| host.len() > domain.len() && host.ends_with(domain))
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        && !host.starts_with('.')
        && !host.contains("..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_authz_region_gtms_and_skype_token() {
        let now = Instant::now();
        let body = json!({
            "tokens": {
                "skypeToken": "skype-jwt-123",
                "expiresIn": 3600
            },
            "regionGtms": {
                "calling_trouterUrl": "https://go-amer.trouter.teams.microsoft.com/v4/a",
                "middleTier": "https://teams.cloud.microsoft/api/mt/amer/",
                "chatService": "https://teams.cloud.microsoft/api/chatsvc/amer/",
                "calling_registrarUrl": "https://teams.cloud.microsoft/registrar/prod/V2/registrations"
            }
        });
        let snap = parse_authz_response(&body, now).expect("valid authz JSON");
        assert_eq!(snap.skype_token, "skype-jwt-123");
        assert_eq!(
            snap.calling_trouter_host.as_deref(),
            Some("go-amer.trouter.teams.microsoft.com")
        );
        assert_eq!(snap.mt_region, "amer");
        assert_eq!(
            snap.middle_tier_url.as_deref(),
            Some("https://teams.cloud.microsoft/api/mt/amer")
        );
        assert!(snap.is_valid(now + Duration::from_secs(60)));
        assert!(!snap.is_valid(now + Duration::from_secs(3600)));
    }

    #[test]
    fn rejects_untrusted_trouter_host_and_defaults_region() {
        let now = Instant::now();
        let body = json!({
            "tokens": { "skypeToken": "tok" },
            "regionGtms": {
                "calling_trouterUrl": "https://go-eu.trouter.teams.microsoft.com.evil.example/v4/a"
            }
        });
        let snap = parse_authz_response(&body, now).expect("parse ok");
        assert!(snap.calling_trouter_host.is_none());
        assert_eq!(snap.mt_region, "emea");
    }

    #[tokio::test]
    async fn fetches_and_caches_from_local_mock_http_server() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf).await;
            let payload = r#"{"tokens":{"skypeToken":"mock-skype","expiresIn":1800},"regionGtms":{"calling_trouterUrl":"https://go-eu.trouter.teams.microsoft.com","middleTier":"https://teams.cloud.microsoft/api/mt/emea"}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let cache = AuthzRegionCache::with_url(format!("http://{addr}/api/authsvc/v1.0/authz"));
        let snap = cache
            .fetch_with_bearer("aad-token", AccountKind::WorkOrSchool)
            .await
            .unwrap();
        assert_eq!(snap.skype_token, "mock-skype");
        assert_eq!(
            snap.calling_trouter_host.as_deref(),
            Some("go-eu.trouter.teams.microsoft.com")
        );
        server.await.unwrap();
    }
}
