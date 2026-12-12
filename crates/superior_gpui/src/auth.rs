//! Microsoft native-client authentication adapted from the Tauri auth service.
//! A short-lived Qt login window receives the nativeclient callback; the main
//! application window never hosts web content.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};
use keyring::Entry;
use serde::Deserialize;
use sha2::Digest as _;
use tokio::sync::{Mutex, RwLock, watch};
use url::Url;

const CLIENT_ID: &str = "1fec8e78-bce4-4aaf-ab1b-5451cc387264";
const TENANT: &str = "common";
const INITIAL_SCOPE: &str = "https://api.spaces.skype.com/.default offline_access";
const REDIRECT_URI: &str = "https://login.microsoftonline.com/common/oauth2/nativeclient";
// Keep the in-development GPUI login separate from the Qt application's
// Keychain/credential entry so the migrated UI can exercise a fresh sign-in.
// Deliberately switch this namespace only at the Qt-to-GPUI release cutover.
const CREDENTIAL_SERVICE: &str = "com.superiorteams.app.gpui-dev";
const CREDENTIAL_USER: &str = "microsoft.refresh-token";
const LOGIN_TTL: Duration = Duration::from_secs(10 * 60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";

#[derive(Clone, Debug)]
pub struct AuthStatus {
    pub authenticated: bool,
    pub sign_in_pending: bool,
}

#[derive(Clone, Debug)]
pub struct LoginStart {
    pub authorize_url: String,
}

#[derive(Clone, Debug)]
pub struct AuthError {
    pub code: &'static str,
    pub message: String,
}

impl AuthError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn ui_issue_json(&self) -> String {
        crate::errors::ui_issue_json(self.code)
    }
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AuthError {}

struct ReauthState {
    required: AtomicBool,
    tx: watch::Sender<bool>,
}

impl Default for ReauthState {
    fn default() -> Self {
        let (tx, _) = watch::channel(false);
        Self {
            required: AtomicBool::new(false),
            tx,
        }
    }
}

#[derive(Default)]
struct TokenCache {
    by_scope: RwLock<HashMap<String, CachedToken>>,
    refresh_lock: Mutex<Option<(Instant, u16)>>,
    reauth: ReauthState,
}

struct CachedToken {
    value: String,
    expires_at: Instant,
}

#[derive(Clone)]
pub struct AuthService {
    http: reqwest::Client,
    token_endpoint: String,
    credentials: Arc<dyn RefreshTokenStore>,
    pending: Arc<Mutex<Option<PendingLogin>>>,
    tokens: Arc<TokenCache>,
}

trait RefreshTokenStore: Send + Sync {
    fn load(&self) -> Result<Option<String>, ()>;
    fn save(&self, value: &str) -> Result<(), ()>;
    fn delete(&self) -> Result<(), ()>;
}

struct SystemRefreshTokenStore;

impl RefreshTokenStore for SystemRefreshTokenStore {
    fn load(&self) -> Result<Option<String>, ()> {
        let entry = Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER).map_err(|_| ())?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn save(&self, value: &str) -> Result<(), ()> {
        Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER)
            .and_then(|entry| entry.set_password(value))
            .map_err(|_| ())
    }

    fn delete(&self) -> Result<(), ()> {
        let entry = Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER).map_err(|_| ())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(()),
        }
    }
}

struct PendingLogin {
    verifier: String,
    state: String,
    created_at: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
    error_description: Option<String>,
}

impl AuthService {
    pub fn new() -> Self {
        Self::with_dependencies(Arc::new(SystemRefreshTokenStore), token_url())
    }

    fn with_dependencies(credentials: Arc<dyn RefreshTokenStore>, token_endpoint: String) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(HTTP_TIMEOUT)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            token_endpoint,
            credentials,
            pending: Arc::new(Mutex::new(None)),
            tokens: Arc::new(TokenCache::default()),
        }
    }

    pub async fn status(&self) -> Result<AuthStatus, AuthError> {
        Ok(AuthStatus {
            authenticated: self.load_refresh_token().await?.is_some(),
            sign_in_pending: self.pending.lock().await.is_some(),
        })
    }

    /// Match the Tauri auth-status contract: a saved refresh credential means
    /// the account is signed in. Audience tokens are acquired lazily by each
    /// service, so a Teams token grant must not block restoring the UI/cache.
    pub async fn restore_session(&self) -> Result<bool, AuthError> {
        Ok(self.load_refresh_token().await?.is_some())
    }

    /// Begin authorization-code + PKCE for the transient native login window.
    pub async fn begin_sign_in(&self) -> Result<LoginStart, AuthError> {
        self.begin_sign_in_with_prompt("select_account").await
    }

    /// Begin interactive reauthentication while keeping the existing session UI
    /// open (matches Teams' `prompt=login` banner CTA flow).
    pub async fn begin_reauthenticate(&self) -> Result<LoginStart, AuthError> {
        self.begin_sign_in_with_prompt("login").await
    }

    async fn begin_sign_in_with_prompt(&self, prompt: &str) -> Result<LoginStart, AuthError> {
        let mut pending = self.pending.lock().await;
        if pending.is_some() {
            return Err(AuthError::new(
                "auth_in_progress",
                "A entrada Microsoft já está em andamento.",
            ));
        }
        let mut refresh_state = self.tokens.refresh_lock.lock().await;
        self.tokens.by_scope.write().await.clear();
        *refresh_state = None;
        drop(refresh_state);

        let verifier = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let state = uuid::Uuid::new_v4().simple().to_string();
        let challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
        *pending = Some(PendingLogin {
            verifier,
            state: state.clone(),
            created_at: Instant::now(),
        });
        Ok(LoginStart {
            authorize_url: authorize_url_with_prompt(&challenge, &state, prompt),
        })
    }

    pub fn reauth_required(&self) -> bool {
        self.tokens.reauth.required.load(Ordering::Acquire)
    }

    pub fn subscribe_reauth(&self) -> watch::Receiver<bool> {
        self.tokens.reauth.tx.subscribe()
    }

    pub fn mark_reauth_required(&self) {
        if !self.tokens.reauth.required.swap(true, Ordering::AcqRel) {
            let _ = self.tokens.reauth.tx.send(true);
        }
    }

    pub fn clear_reauth_required(&self) {
        if self.tokens.reauth.required.swap(false, Ordering::AcqRel) {
            let _ = self.tokens.reauth.tx.send(false);
        }
    }

    /// Consume a nativeclient callback exactly once and exchange its code.
    pub async fn complete_sign_in(&self, callback: &str) -> Result<(), AuthError> {
        let pending = self.pending.lock().await.take().ok_or_else(|| {
            AuthError::new(
                "auth_callback_unexpected",
                "A entrada Microsoft expirou. Tente novamente.",
            )
        })?;
        if pending.created_at.elapsed() > LOGIN_TTL {
            return Err(AuthError::new(
                "auth_callback_expired",
                "A entrada Microsoft expirou. Tente novamente.",
            ));
        }
        let callback = Url::parse(callback).map_err(|_| {
            AuthError::new("auth_callback_invalid", "O retorno Microsoft é inválido.")
        })?;
        let code = validate_callback(&callback, &pending.state)?;

        let response = self
            .http
            .post(self.token_endpoint.clone())
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", REDIRECT_URI),
                ("client_id", CLIENT_ID),
                ("code_verifier", pending.verifier.as_str()),
            ])
            .send()
            .await
            .map_err(|_| {
                AuthError::new(
                    "auth_exchange_unavailable",
                    "Não foi possível concluir a entrada Microsoft. Verifique a conexão.",
                )
            })?;
        let status = response.status();
        let body: TokenResponse = response.json().await.map_err(|_| {
            AuthError::new(
                "auth_exchange_invalid",
                "A Microsoft retornou uma resposta de entrada inválida.",
            )
        })?;
        if !status.is_success() {
            let code = body.error.unwrap_or_else(|| "exchange_failed".into());
            let detail = body
                .error_description
                .as_deref()
                .map(sanitize_auth_error_detail)
                .filter(|detail| !detail.is_empty());
            return Err(AuthError::new(
                "auth_exchange_rejected",
                detail.map_or_else(
                    || {
                        if code == "invalid_grant" {
                            "A autorização expirou ou foi recusada. Tente entrar novamente."
                                .to_owned()
                        } else {
                            "A Microsoft recusou a entrada. Tente novamente.".to_owned()
                        }
                    },
                    |detail| format!("A Microsoft recusou a entrada ({code}): {detail}"),
                ),
            ));
        }

        let refresh_token = body
            .refresh_token
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AuthError::new(
                    "auth_refresh_token_missing",
                    "A Microsoft não forneceu uma sessão renovável. Tente entrar novamente.",
                )
            })?;
        self.save_refresh_token(refresh_token).await?;
        self.clear_reauth_required();
        // Match the Tauri flow: the authorization-code token belongs to the
        // initial `api.spaces.skype.com/.default` grant. Do not cache it under
        // the separate IC3/ChatSvc audience; that token is acquired lazily.
        Ok(())
    }

    pub async fn cancel_sign_in(&self) {
        self.pending.lock().await.take();
    }

    /// Return a short-lived audience-scoped token. Access tokens remain only
    /// in memory; refresh tokens are held by the platform credential store.
    pub async fn access_token(&self, resource: &str, scope: &str) -> Result<String, AuthError> {
        self.access_token_inner(resource, scope, false, None).await
    }

    /// Force a refresh-token grant for a resource after a service rejects an
    /// otherwise unexpired access token (for example, Teams CAE revocation).
    pub async fn refresh_access_token(
        &self,
        resource: &str,
        scope: &str,
    ) -> Result<String, AuthError> {
        self.access_token_inner(resource, scope, true, None).await
    }

    /// Force a refresh-token grant forwarding a `claims` challenge extracted
    /// from an HTTP 401/403 `WWW-Authenticate` header (e.g. CAE IP/Conditional Access).
    pub async fn refresh_access_token_with_claims(
        &self,
        resource: &str,
        scope: &str,
        claims: Option<&str>,
    ) -> Result<String, AuthError> {
        self.access_token_inner(resource, scope, true, claims).await
    }

    /// When an authenticated HTTP call receives `401` (or `403` carrying a
    /// `WWW-Authenticate` CAE `claims` challenge), refresh the scoped token once.
    pub async fn retry_token_for_http_challenge(
        &self,
        status: reqwest::StatusCode,
        headers: &reqwest::header::HeaderMap,
        resource: &str,
        scope: &str,
    ) -> Result<Option<String>, AuthError> {
        let claims = parse_www_authenticate_claims(headers);
        if status == reqwest::StatusCode::UNAUTHORIZED
            || (status == reqwest::StatusCode::FORBIDDEN && claims.is_some())
        {
            return self
                .refresh_access_token_with_claims(resource, scope, claims.as_deref())
                .await
                .map(Some);
        }
        Ok(None)
    }

    pub fn note_unrecovered_auth_status(&self, status: reqwest::StatusCode) {
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.mark_reauth_required();
        }
    }

    async fn access_token_inner(
        &self,
        resource: &str,
        scope: &str,
        force_refresh: bool,
        claims: Option<&str>,
    ) -> Result<String, AuthError> {
        let requested_scope = refresh_scope(resource, scope);
        let force_refresh = force_refresh || claims.is_some();
        if !force_refresh && let Some(token) = self.cached_token(&requested_scope).await {
            return Ok(token);
        }

        let mut refresh_backoff = self.tokens.refresh_lock.lock().await;
        if !force_refresh && let Some(token) = self.cached_token(&requested_scope).await {
            return Ok(token);
        }
        if force_refresh {
            self.tokens.by_scope.write().await.remove(&requested_scope);
        }
        if let Some((retry_at, status)) = *refresh_backoff
            && Instant::now() < retry_at
        {
            return Err(match status {
                429 => AuthError::new(
                    "auth_token_rate_limited",
                    "A Microsoft limitou as solicitações. Tente novamente em instantes.",
                ),
                _ => AuthError::new(
                    "auth_token_endpoint_unavailable",
                    "Não foi possível renovar a sessão Microsoft agora.",
                ),
            });
        }
        let refresh_token = match self.load_refresh_token().await? {
            Some(token) => token,
            None => {
                self.mark_reauth_required();
                return Err(AuthError::new("auth_required", "Conecte sua conta Microsoft."));
            }
        };
        let mut form_fields = vec![
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT_ID),
            ("refresh_token", refresh_token.as_str()),
            ("scope", requested_scope.as_str()),
        ];
        if let Some(claims) = claims.filter(|value| !value.trim().is_empty()) {
            form_fields.push(("claims", claims));
        }
        let response = match self
            .http
            .post(self.token_endpoint.clone())
            .form(&form_fields)
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => {
                *refresh_backoff = Some((Instant::now() + Duration::from_secs(5), 0));
                return Err(AuthError::new(
                    "auth_token_endpoint_unavailable",
                    "Não foi possível renovar a sessão Microsoft agora.",
                ));
            }
        };
        let status = response.status();
        if status.is_server_error() {
            *refresh_backoff = Some((Instant::now() + Duration::from_secs(5), 0));
            return Err(AuthError::new(
                "auth_token_endpoint_unavailable",
                "Não foi possível renovar a sessão Microsoft agora.",
            ));
        }
        if status.as_u16() == 429 {
            let retry_seconds = retry_after_seconds(
                response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok()),
            );
            *refresh_backoff = Some((Instant::now() + Duration::from_secs(retry_seconds), 429));
            return Err(AuthError::new(
                "auth_token_rate_limited",
                "A Microsoft limitou as solicitações. Tente novamente em instantes.",
            ));
        }
        let body: TokenResponse = match response.json().await {
            Ok(body) => body,
            Err(_) => {
                *refresh_backoff = Some((Instant::now() + Duration::from_secs(5), 0));
                return Err(AuthError::new(
                    "auth_token_response_invalid",
                    "A Microsoft retornou uma resposta de token inválida.",
                ));
            }
        };
        *refresh_backoff = None;
        if !status.is_success() {
            if is_interaction_required_token_error(
                body.error.as_deref(),
                body.error_description.as_deref(),
            ) {
                self.tokens.by_scope.write().await.clear();
                self.mark_reauth_required();
                return Err(AuthError::new(
                    "auth_required",
                    "A sessão Microsoft expirou. Entre novamente.",
                ));
            }
            let code = body.error.as_deref().unwrap_or("token_refresh_rejected");
            let detail = body
                .error_description
                .as_deref()
                .map(sanitize_auth_error_detail)
                .filter(|detail| !detail.is_empty());
            return Err(AuthError::new(
                "auth_token_refresh_rejected",
                detail.map_or_else(
                    || format!("A Microsoft recusou a renovação da sessão ({code})."),
                    |detail| {
                        format!("A Microsoft recusou a renovação da sessão ({code}): {detail}")
                    },
                ),
            ));
        }
        let access_token = body
            .access_token
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AuthError::new(
                    "auth_access_token_missing",
                    "A Microsoft não retornou um token de acesso.",
                )
            })?;
        if let Some(rotated) = body.refresh_token.filter(|value| !value.is_empty()) {
            self.save_refresh_token(rotated).await?;
        }
        let expires_in = body.expires_in.unwrap_or(3600);
        self.cache_token(requested_scope, access_token.clone(), expires_in)
            .await;
        self.clear_reauth_required();
        Ok(access_token)
    }

    pub async fn sign_out(&self) -> Result<(), AuthError> {
        let mut refresh_state = self.tokens.refresh_lock.lock().await;
        // Clear the OS credential before reporting sign-out to the UI.
        self.delete_refresh_token().await?;
        self.tokens.by_scope.write().await.clear();
        *refresh_state = None;
        self.pending.lock().await.take();
        self.clear_reauth_required();
        Ok(())
    }

    async fn cached_token(&self, scope: &str) -> Option<String> {
        self.tokens
            .by_scope
            .read()
            .await
            .get(scope)
            .filter(|token| token.expires_at > Instant::now())
            .map(|token| token.value.clone())
    }

    async fn cache_token(&self, scope: String, value: String, expires_in: u64) {
        let usable_for = Duration::from_secs(expires_in.saturating_sub(120).max(30));
        self.tokens.by_scope.write().await.insert(
            scope,
            CachedToken {
                value,
                expires_at: Instant::now() + usable_for,
            },
        );
    }

    async fn load_refresh_token(&self) -> Result<Option<String>, AuthError> {
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.load())
            .await
            .map_err(|_| AuthError::new("auth_credential_store", "O cofre seguro não respondeu."))?
            .map_err(|_| {
                AuthError::new(
                    "auth_credential_store",
                    "Não foi possível ler a sessão segura.",
                )
            })
    }

    async fn save_refresh_token(&self, value: String) -> Result<(), AuthError> {
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.save(&value))
            .await
            .map_err(|_| AuthError::new("auth_credential_store", "O cofre seguro não respondeu."))?
            .map_err(|_| {
                AuthError::new(
                    "auth_credential_store",
                    "Não foi possível salvar a sessão segura.",
                )
            })
    }

    async fn delete_refresh_token(&self) -> Result<(), AuthError> {
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.delete())
            .await
            .map_err(|_| AuthError::new("auth_credential_store", "O cofre seguro não respondeu."))?
            .map_err(|_| {
                AuthError::new(
                    "auth_credential_store",
                    "Não foi possível remover a sessão segura.",
                )
            })
    }
}

impl Default for AuthService {
    fn default() -> Self {
        Self::new()
    }
}

fn validate_callback(url: &Url, expected_state: &str) -> Result<String, AuthError> {
    if url.scheme() != "https"
        || !url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("login.microsoftonline.com"))
        || !url
            .path()
            .eq_ignore_ascii_case("/common/oauth2/nativeclient")
    {
        return Err(AuthError::new(
            "auth_callback_invalid",
            "O retorno Microsoft é inválido.",
        ));
    }
    let pairs = url.query_pairs().into_owned().collect::<HashMap<_, _>>();
    if pairs.get("state").map(String::as_str) != Some(expected_state) {
        return Err(AuthError::new(
            "auth_callback_state_mismatch",
            "A validação da entrada Microsoft falhou.",
        ));
    }
    if pairs.contains_key("error") {
        let code = pairs.get("error").map(String::as_str).unwrap_or("unknown");
        let detail = pairs
            .get("error_description")
            .map(|detail| sanitize_auth_error_detail(detail))
            .filter(|detail| !detail.is_empty());
        return Err(AuthError::new(
            "auth_callback_denied",
            detail.map_or_else(
                || format!("A Microsoft recusou a solicitação de entrada ({code})."),
                |detail| format!("A Microsoft recusou a solicitação de entrada ({code}): {detail}"),
            ),
        ));
    }
    pairs
        .get("code")
        .filter(|value| !value.is_empty())
        .cloned()
        .ok_or_else(|| {
            AuthError::new(
                "auth_callback_code_missing",
                "A Microsoft não retornou um código de entrada.",
            )
        })
}

fn sanitize_auth_error_detail(detail: &str) -> String {
    detail
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(420)
        .collect()
}

fn retry_after_seconds(value: Option<&str>) -> u64 {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(30)
        .clamp(1, 900)
}

/// Extract an OAuth2/CAE `claims` JSON challenge from HTTP `WWW-Authenticate`
/// headers (e.g. `Bearer ..., error="insufficient_claims", claims="eyJ..."`).
pub fn parse_www_authenticate_claims(headers: &reqwest::header::HeaderMap) -> Option<String> {
    for value in headers.get_all(reqwest::header::WWW_AUTHENTICATE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        let body = raw
            .strip_prefix("Bearer ")
            .or_else(|| raw.strip_prefix("bearer "))
            .unwrap_or(raw);
        for segment in body.split(',') {
            let segment = segment.trim();
            let Some((key, val)) = segment.split_once('=') else {
                continue;
            };
            if !key.trim().eq_ignore_ascii_case("claims") {
                continue;
            }
            let quoted = val.trim().trim_matches('"').trim();
            if quoted.is_empty() {
                continue;
            }
            if quoted.starts_with('{') {
                return Some(quoted.to_owned());
            }
            for engine in [&URL_SAFE_NO_PAD, &URL_SAFE, &STANDARD, &STANDARD_NO_PAD] {
                if let Ok(decoded) = engine.decode(quoted)
                    && let Ok(text) = String::from_utf8(decoded)
                    && text.trim_start().starts_with('{')
                {
                    return Some(text);
                }
            }
        }
    }
    None
}

fn is_interaction_required_token_error(error: Option<&str>, description: Option<&str>) -> bool {
    if error.is_some_and(|code| {
        matches!(
            code,
            "invalid_grant"
                | "interaction_required"
                | "login_required"
                | "consent_required"
                | "refresh_token_expired"
                | "bad_token"
        )
    }) {
        return true;
    }
    description.is_some_and(|desc| {
        [
            "AADSTS53003",
            "AADSTS50076",
            "AADSTS50078",
            "AADSTS50079",
            "AADSTS50158",
            "AADSTS700082",
            "AADSTS50173",
        ]
        .iter()
        .any(|aad| desc.contains(aad))
    })
}

fn authorize_url(challenge: &str, state: &str) -> String {
    authorize_url_with_prompt(challenge, state, "select_account")
}

fn authorize_url_with_prompt(challenge: &str, state: &str, prompt: &str) -> String {
    let mut url = Url::parse(&format!(
        "https://login.microsoftonline.com/{TENANT}/oauth2/v2.0/authorize"
    ))
    .expect("Microsoft authorization endpoint is fixed and valid");
    url.query_pairs_mut()
        .append_pair("client_id", CLIENT_ID)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("response_mode", "query")
        .append_pair("scope", INITIAL_SCOPE)
        .append_pair("prompt", prompt)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    url.into()
}

fn token_url() -> String {
    format!("https://login.microsoftonline.com/{TENANT}/oauth2/v2.0/token")
}

fn refresh_scope(resource: &str, scope: &str) -> String {
    let resource = resource.trim_end_matches('/');
    let requested = if resource.eq_ignore_ascii_case("https://graph.microsoft.com")
        || resource.eq_ignore_ascii_case(IC3_RESOURCE)
        || resource.eq_ignore_ascii_case("https://api.spaces.skype.com")
        || resource.eq_ignore_ascii_case("https://presence.teams.microsoft.com")
    {
        format!("{resource}/.default")
    } else {
        format!("{resource}/{scope}")
    };
    format!("{requested} offline_access")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MemoryRefreshTokenStore(std::sync::Mutex<Option<String>>);

    impl RefreshTokenStore for MemoryRefreshTokenStore {
        fn load(&self) -> Result<Option<String>, ()> {
            Ok(self.0.lock().expect("memory store lock").clone())
        }

        fn save(&self, value: &str) -> Result<(), ()> {
            *self.0.lock().expect("memory store lock") = Some(value.to_owned());
            Ok(())
        }

        fn delete(&self) -> Result<(), ()> {
            self.0.lock().expect("memory store lock").take();
            Ok(())
        }
    }

    async fn mock_token_endpoint(
        status: &'static str,
        response_body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock OAuth endpoint");
        let address = listener.local_addr().expect("mock endpoint address");
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept OAuth request");
            let mut request = Vec::new();
            let mut chunk = [0_u8; 2048];
            loop {
                let count = stream.read(&mut chunk).await.expect("read OAuth request");
                assert!(count > 0, "OAuth client closed before sending a request");
                request.extend_from_slice(&chunk[..count]);
                let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n")
                else {
                    continue;
                };
                let header = String::from_utf8_lossy(&request[..header_end]);
                let content_length = header
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if request.len() >= header_end + 4 + content_length {
                    break;
                }
            }
            let request_text = String::from_utf8(request).expect("request is UTF-8");
            let body = response_body;
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write OAuth response");
            request_text
        });
        (format!("http://{address}/token"), task)
    }

    #[tokio::test]
    async fn authorization_code_flow_validates_pkce_and_persists_only_refresh_token() {
        let (endpoint, server) = mock_token_endpoint(
            "200 OK",
            r#"{"access_token":"authorization-code-token","refresh_token":"test-refresh-token","expires_in":3600}"#,
        )
        .await;
        let credentials = Arc::new(MemoryRefreshTokenStore::default());
        let auth = AuthService::with_dependencies(credentials.clone(), endpoint);

        let login = auth.begin_sign_in().await.expect("begin sign-in");
        let authorize = Url::parse(&login.authorize_url).expect("authorize URL");
        let authorize_fields = authorize
            .query_pairs()
            .into_owned()
            .collect::<HashMap<_, _>>();
        let state = authorize_fields.get("state").expect("OAuth state").clone();
        let pending = auth.pending.lock().await;
        let verifier = pending
            .as_ref()
            .expect("pending PKCE login")
            .verifier
            .clone();
        let expected_challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
        drop(pending);
        assert_eq!(
            authorize_fields.get("code_challenge"),
            Some(&expected_challenge)
        );

        let callback = format!("{REDIRECT_URI}?code=mock-code&state={state}");
        auth.complete_sign_in(&callback)
            .await
            .expect("exchange authorization code");

        let request = server.await.expect("mock server completes");
        let (headers, form_body) = request.split_once("\r\n\r\n").expect("HTTP body");
        assert!(headers.starts_with("POST /token HTTP/1.1"));
        let fields = url::form_urlencoded::parse(form_body.as_bytes())
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(
            fields.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(fields.get("code").map(String::as_str), Some("mock-code"));
        assert_eq!(fields.get("code_verifier"), Some(&verifier));
        assert_eq!(
            fields.get("redirect_uri").map(String::as_str),
            Some(REDIRECT_URI)
        );
        assert_eq!(
            credentials.load().unwrap().as_deref(),
            Some("test-refresh-token")
        );
        assert!(auth.tokens.by_scope.read().await.is_empty());
    }

    #[tokio::test]
    async fn refresh_grant_rotates_credential_and_caches_the_requested_audience() {
        let (endpoint, server) = mock_token_endpoint(
            "200 OK",
            r#"{"access_token":"ic3-access-token","refresh_token":"rotated-refresh-token","expires_in":3600}"#,
        )
        .await;
        let credentials = Arc::new(MemoryRefreshTokenStore::default());
        credentials.save("initial-refresh-token").unwrap();
        let auth = AuthService::with_dependencies(credentials.clone(), endpoint);

        let token = auth
            .access_token(IC3_RESOURCE, IC3_SCOPE)
            .await
            .expect("refresh Teams access token");
        assert_eq!(token, "ic3-access-token");
        assert_eq!(
            credentials.load().unwrap().as_deref(),
            Some("rotated-refresh-token")
        );
        assert_eq!(
            auth.access_token(IC3_RESOURCE, IC3_SCOPE)
                .await
                .expect("reuse cached access token"),
            "ic3-access-token"
        );

        let request = server.await.expect("mock server completes");
        let (_, form_body) = request.split_once("\r\n\r\n").expect("HTTP body");
        let fields = url::form_urlencoded::parse(form_body.as_bytes())
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(
            fields.get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            fields.get("refresh_token").map(String::as_str),
            Some("initial-refresh-token")
        );
        assert_eq!(
            fields.get("scope").map(String::as_str),
            Some("https://ic3.teams.office.com/.default offline_access")
        );
    }

    #[test]
    fn authorization_keeps_tauri_tenant_client_and_initial_scope() {
        let url = Url::parse(&authorize_url(
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "test-state",
        ))
        .unwrap();
        let query = url.query_pairs().into_owned().collect::<HashMap<_, _>>();
        assert_eq!(query.get("client_id").map(String::as_str), Some(CLIENT_ID));
        assert_eq!(url.path(), "/common/oauth2/v2.0/authorize");
        assert_eq!(
            query.get("redirect_uri").map(String::as_str),
            Some(REDIRECT_URI)
        );
        assert_eq!(query.get("scope").map(String::as_str), Some(INITIAL_SCOPE));
        assert_eq!(
            query.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(query.get("state").map(String::as_str), Some("test-state"));
    }

    #[test]
    fn authorization_never_uses_a_dynamic_localhost_redirect() {
        let url = Url::parse(&authorize_url("challenge", "state")).unwrap();
        let redirect = url
            .query_pairs()
            .find(|(key, _)| key == "redirect_uri")
            .map(|(_, value)| value.into_owned());
        assert_eq!(redirect.as_deref(), Some(REDIRECT_URI));
        assert!(!redirect.unwrap().starts_with("http://localhost:"));
    }

    #[test]
    fn callback_requires_microsoft_nativeclient_and_matching_state() {
        let valid = Url::parse(
            "https://login.microsoftonline.com/common/oauth2/nativeclient?code=abc&state=expected",
        )
        .unwrap();
        assert_eq!(validate_callback(&valid, "expected").unwrap(), "abc");
        assert_eq!(
            validate_callback(&valid, "different").unwrap_err().code,
            "auth_callback_state_mismatch"
        );
        let remote =
            Url::parse("https://example.com/common/oauth2/nativeclient?code=abc&state=expected")
                .unwrap();
        assert_eq!(
            validate_callback(&remote, "expected").unwrap_err().code,
            "auth_callback_invalid"
        );
        let wrong_path =
            Url::parse("https://login.microsoftonline.com/other/path?code=abc&state=expected")
                .unwrap();
        assert_eq!(
            validate_callback(&wrong_path, "expected").unwrap_err().code,
            "auth_callback_invalid"
        );
        let denied = Url::parse("https://login.microsoftonline.com/common/oauth2/nativeclient?error=access_denied&state=expected").unwrap();
        assert_eq!(
            validate_callback(&denied, "expected").unwrap_err().code,
            "auth_callback_denied"
        );
        let detailed = Url::parse("https://login.microsoftonline.com/common/oauth2/nativeclient?error=access_denied&error_description=Test%20%20AADSTS50011&state=expected").unwrap();
        let error = validate_callback(&detailed, "expected").unwrap_err();
        assert!(error.message.contains("AADSTS50011"));
        assert!(!error.message.contains("  "));
    }

    #[test]
    fn refresh_scopes_match_the_tauri_audience_policy() {
        assert_eq!(
            refresh_scope(IC3_RESOURCE, IC3_SCOPE),
            "https://ic3.teams.office.com/.default offline_access"
        );
        assert_eq!(
            refresh_scope("https://graph.microsoft.com/", "Chat.Read"),
            "https://graph.microsoft.com/.default offline_access"
        );
        assert_eq!(
            refresh_scope("https://custom.example", "items.read"),
            "https://custom.example/items.read offline_access"
        );
    }

    #[test]
    fn retry_after_is_bounded_to_the_tauri_backoff_window() {
        assert_eq!(retry_after_seconds(Some("0")), 1);
        assert_eq!(retry_after_seconds(Some("45")), 45);
        assert_eq!(retry_after_seconds(Some("1200")), 900);
        assert_eq!(retry_after_seconds(Some("invalid")), 30);
        assert_eq!(retry_after_seconds(None), 30);
    }

    #[test]
    fn parses_base64_and_json_claims_from_www_authenticate_headers() {
        let claim_json = r#"{"access_token":{"xms_cc":{"values":["CP1"]}}}"#;
        let encoded = STANDARD.encode(claim_json);
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::WWW_AUTHENTICATE,
            format!(r#"Bearer authorization_uri="https://login.microsoftonline.com/common/oauth2/authorize", error="insufficient_claims", claims="{encoded}""#)
                .parse()
                .unwrap(),
        );
        assert_eq!(
            parse_www_authenticate_claims(&headers).as_deref(),
            Some(claim_json)
        );
    }

    #[tokio::test]
    async fn interaction_required_refresh_sets_reauth_flag_until_recovered() {
        let (endpoint, server) = mock_token_endpoint(
            "400 Bad Request",
            r#"{"error":"interaction_required","error_description":"AADSTS53003: Access has been blocked by Conditional Access policies."}"#,
        )
        .await;
        let credentials = Arc::new(MemoryRefreshTokenStore::default());
        credentials.save("initial-refresh-token").unwrap();
        let auth = AuthService::with_dependencies(credentials.clone(), endpoint);
        let rx = auth.subscribe_reauth();

        let err = auth
            .refresh_access_token_with_claims(
                IC3_RESOURCE,
                IC3_SCOPE,
                Some(r#"{"access_token":{"xms_cc":{"values":["CP1"]}}}"#),
            )
            .await
            .expect_err("conditional access failure returns auth_required");
        assert_eq!(err.code, "auth_required");
        assert!(auth.reauth_required());
        assert!(*rx.borrow());
        // Refresh token stays available for silent recovery if VPN returns.
        assert_eq!(
            credentials.load().unwrap().as_deref(),
            Some("initial-refresh-token")
        );

        let request = server.await.expect("mock server completes");
        let (_, form_body) = request.split_once("\r\n\r\n").expect("HTTP body");
        let fields = url::form_urlencoded::parse(form_body.as_bytes())
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(
            fields.get("claims").map(String::as_str),
            Some(r#"{"access_token":{"xms_cc":{"values":["CP1"]}}}"#)
        );

        auth.clear_reauth_required();
        assert!(!auth.reauth_required());
        assert!(!*rx.borrow());
    }
}
