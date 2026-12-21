//! Microsoft authorization-code authentication with PKCE and a nativeclient callback.

// Opt-in profiling fields are intentionally compiled out by the default build.
#![cfg_attr(
    not(feature = "dev-profiling"),
    allow(unused_variables, unused_assignments)
)]

use crate::startup_trace::TraceHttpRequest as _;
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
use tokio::sync::{Mutex, RwLock, oneshot, watch};
use url::Url;

#[cfg(test)]
use crate::domain::account::WORK_INITIAL_SCOPE;
use crate::domain::account::{
    AccountAuthConfig, AccountCapabilities, AccountKind, DEFAULT_PROFILE_ID, OAUTH_REDIRECT_URI,
    WORK_CLIENT_ID, normalize_profile_id,
};

pub(crate) const CLIENT_ID: &str = WORK_CLIENT_ID;
const GRAPH_CUSTOM_EMOJI_SCOPE: &str = "TeamworkCustomEmoji.Read";
#[cfg(test)]
const INITIAL_SCOPE: &str = WORK_INITIAL_SCOPE;
const CALLBACK_TTL: Duration = Duration::from_secs(10 * 60);
pub(crate) const REDIRECT_URI: &str = OAUTH_REDIRECT_URI;
// Keep the in-development GPUI login separate from the Qt application's
// Keychain/credential entry so the migrated UI can exercise a fresh sign-in.
// Deliberately switch this namespace only at the Qt-to-GPUI release cutover.
const CREDENTIAL_SERVICE: &str = "com.superiorteams.app.gpui-dev";
const CREDENTIAL_USER: &str = "microsoft.refresh-token";
const ACCOUNT_CREDENTIAL_USER: &str = "microsoft.account-id";
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const IC3_RESOURCE: &str = "https://ic3.teams.office.com";
const IC3_SCOPE: &str = "Teams.AccessAsUser.All";

#[cfg(feature = "dev-profiling")]
macro_rules! auth_profile {
    ($level:ident, $($fields:tt)*) => {
        tracing::$level!(target: "superior_teams::auth", $($fields)*);
    };
}

#[cfg(not(feature = "dev-profiling"))]
macro_rules! auth_profile {
    ($level:ident, $($fields:tt)*) => {};
}

#[derive(Clone, Debug)]
pub struct AuthStatus {
    pub authenticated: bool,
    pub sign_in_pending: bool,
}

#[derive(Clone, Debug)]
pub struct LoginStart {
    pub browser_url: String,
    pub user_code: String,
    pub verification_uri: String,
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

#[derive(Clone, Copy)]
struct EmbeddedClient<'a> {
    client_id: &'a str,
    redirect_uri: &'a str,
    broker_redirect_uri: &'a str,
}

#[derive(Clone)]
pub struct AuthService {
    http: reqwest::Client,
    auth_config: Arc<std::sync::RwLock<AccountAuthConfig>>,
    token_endpoint_override: Option<String>,
    credentials: Arc<dyn RefreshTokenStore>,
    pending: Arc<Mutex<Option<PendingLogin>>>,
    tokens: Arc<TokenCache>,
}

trait RefreshTokenStore: Send + Sync {
    fn load(&self) -> Result<Option<String>, ()>;
    fn save(&self, value: &str) -> Result<(), ()>;
    fn delete(&self) -> Result<(), ()>;
    fn load_account_id(&self) -> Result<Option<String>, ()>;
    fn save_account_id(&self, value: &str) -> Result<(), ()>;
    fn delete_account_id(&self) -> Result<(), ()>;
}

struct SystemRefreshTokenStore;

impl RefreshTokenStore for SystemRefreshTokenStore {
    fn load(&self) -> Result<Option<String>, ()> {
        let service = credential_service();
        let user = refresh_credential_user();
        let entry = Entry::new(&service, &user).map_err(|_| ())?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => {
                // First boot of a guest-tenant instance can bootstrap read-only
                // from the parent profile's home refresh token. Rotated tokens
                // are always persisted exclusively under the tenant-scoped key.
                if crate::infrastructure::local::instance_tenant().is_some() {
                    let parent_entry = Entry::new(&service, CREDENTIAL_USER).map_err(|_| ())?;
                    match parent_entry.get_password() {
                        Ok(value) => Ok(Some(value)),
                        Err(keyring::Error::NoEntry) => Ok(None),
                        Err(_) => Err(()),
                    }
                } else {
                    Ok(None)
                }
            }
            Err(_) => Err(()),
        }
    }

    fn save(&self, value: &str) -> Result<(), ()> {
        Entry::new(&credential_service(), &refresh_credential_user())
            .and_then(|entry| entry.set_password(value))
            .map_err(|_| ())
    }

    fn delete(&self) -> Result<(), ()> {
        let entry =
            Entry::new(&credential_service(), &refresh_credential_user()).map_err(|_| ())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(()),
        }
    }

    fn load_account_id(&self) -> Result<Option<String>, ()> {
        let entry =
            Entry::new(&credential_service(), &account_credential_user()).map_err(|_| ())?;
        match entry.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn save_account_id(&self, value: &str) -> Result<(), ()> {
        Entry::new(&credential_service(), &account_credential_user())
            .and_then(|entry| entry.set_password(value))
            .map_err(|_| ())
    }

    fn delete_account_id(&self) -> Result<(), ()> {
        let entry =
            Entry::new(&credential_service(), &account_credential_user()).map_err(|_| ())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(()),
        }
    }
}

fn credential_service_for_profile(profile: &str) -> String {
    let profile = normalize_profile_id(Some(profile));
    if profile == DEFAULT_PROFILE_ID {
        CREDENTIAL_SERVICE.to_owned()
    } else {
        format!("{CREDENTIAL_SERVICE}.profile.{profile}")
    }
}

fn credential_service() -> String {
    credential_service_for_profile(crate::infrastructure::local::instance_profile())
}

fn refresh_credential_user_for_tenant(tenant: Option<&str>) -> String {
    tenant.map_or_else(
        || CREDENTIAL_USER.to_owned(),
        |tenant| format!("{CREDENTIAL_USER}.tenant.{tenant}"),
    )
}

fn refresh_credential_user() -> String {
    refresh_credential_user_for_tenant(crate::infrastructure::local::instance_tenant())
}

fn account_credential_user_for_tenant(tenant: Option<&str>) -> String {
    tenant.map_or_else(
        || ACCOUNT_CREDENTIAL_USER.to_owned(),
        |tenant| format!("{ACCOUNT_CREDENTIAL_USER}.tenant.{tenant}"),
    )
}

fn account_credential_user() -> String {
    account_credential_user_for_tenant(crate::infrastructure::local::instance_tenant())
}

/// Remove stored OS keyring credentials for a secondary profile (and optional tenant).
pub(crate) fn delete_profile_credentials(
    profile_id: &str,
    tenant_id: Option<&str>,
) -> Result<(), String> {
    let service = credential_service_for_profile(profile_id);
    for user in [
        refresh_credential_user_for_tenant(tenant_id),
        account_credential_user_for_tenant(tenant_id),
    ] {
        let entry = Entry::new(&service, &user)
            .map_err(|error| format!("não foi possível abrir o cofre seguro: {error}"))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(error) => {
                return Err(format!(
                    "não foi possível remover a credencial do perfil: {error}"
                ));
            }
        }
    }
    Ok(())
}

struct PendingLogin {
    attempt_id: uuid::Uuid,
    verifier: String,
    state: String,
    callback_tx: Option<oneshot::Sender<String>>,
    callback_rx: Option<oneshot::Receiver<String>>,
    expires_at: Instant,
    cancel_tx: watch::Sender<bool>,
    cancel_rx: watch::Receiver<bool>,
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
        let auth_config = AccountAuthConfig::for_profile(
            crate::infrastructure::local::instance_account_kind(),
            crate::infrastructure::local::instance_tenant(),
        );
        Self::with_config(Arc::new(SystemRefreshTokenStore), auth_config, None)
    }

    #[cfg(test)]
    fn with_dependencies(credentials: Arc<dyn RefreshTokenStore>, token_endpoint: String) -> Self {
        let auth_config = AccountAuthConfig::for_profile(AccountKind::WorkOrSchool, None);
        Self::with_config(credentials, auth_config, Some(token_endpoint))
    }

    fn with_config(
        credentials: Arc<dyn RefreshTokenStore>,
        auth_config: AccountAuthConfig,
        token_endpoint_override: Option<String>,
    ) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(HTTP_TIMEOUT)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            auth_config: Arc::new(std::sync::RwLock::new(auth_config)),
            token_endpoint_override,
            credentials,
            pending: Arc::new(Mutex::new(None)),
            tokens: Arc::new(TokenCache::default()),
        }
    }

    fn current_auth_config(&self) -> AccountAuthConfig {
        self.auth_config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn resolved_token_endpoint(&self) -> String {
        self.token_endpoint_override
            .clone()
            .unwrap_or_else(|| self.current_auth_config().token_endpoint())
    }

    pub fn set_account_kind(&self, kind: AccountKind) {
        crate::infrastructure::local::set_instance_account_kind(kind);
        let updated =
            AccountAuthConfig::for_profile(kind, crate::infrastructure::local::instance_tenant());
        *self
            .auth_config
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = updated;
        if let Ok(mut tokens) = self.tokens.by_scope.try_write() {
            tokens.clear();
        }
    }

    pub fn account_kind(&self) -> AccountKind {
        self.current_auth_config().kind
    }

    pub fn capabilities(&self) -> AccountCapabilities {
        self.account_kind().capabilities()
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn status(&self) -> Result<AuthStatus, AuthError> {
        Ok(AuthStatus {
            authenticated: self.load_refresh_token().await?.is_some(),
            sign_in_pending: self.pending.lock().await.is_some(),
        })
    }

    /// Match the Tauri auth-status contract: a saved refresh credential means
    /// the account is signed in. Audience tokens are acquired lazily by each
    /// service, so a Teams token grant must not block restoring the UI/cache.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn restore_session(&self) -> Result<bool, AuthError> {
        Ok(self.load_refresh_token().await?.is_some())
    }

    /// The account ID is persisted separately from the refresh token in the
    /// platform credential store. Device-code login clears it before replacing
    /// a credential, then the bootstrap binds it only after Graph confirms the
    /// account. This lets warm startup select the correct local database while
    /// offline without guessing from database-file recency.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_account_id(&self) -> Result<Option<String>, AuthError> {
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.load_account_id())
            .await
            .map_err(|_| AuthError::new("auth_credential_store", "O cofre seguro não respondeu."))?
            .map_err(|_| {
                AuthError::new(
                    "auth_credential_store",
                    "Não foi possível ler a identidade segura da sessão.",
                )
            })
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn bind_account_id(&self, account_id: &str) -> Result<(), AuthError> {
        let account_id = account_id.trim().to_owned();
        if account_id.is_empty() || account_id.chars().any(char::is_control) {
            return Err(AuthError::new(
                "account_identity_missing",
                "O Microsoft Graph não retornou o identificador da conta.",
            ));
        }
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.save_account_id(&account_id))
            .await
            .map_err(|_| AuthError::new("auth_credential_store", "O cofre seguro não respondeu."))?
            .map_err(|_| {
                AuthError::new(
                    "auth_credential_store",
                    "Não foi possível salvar a identidade segura da sessão.",
                )
            })
    }

    /// Start Microsoft's authorization-code + PKCE flow in a temporary native WebView.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn begin_sign_in(&self) -> Result<LoginStart, AuthError> {
        self.begin_authorization("consent").await
    }

    /// Cancel any stale attempt and require Microsoft to authenticate the user
    /// again instead of reusing the prior browser session.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn restart_sign_in(&self) -> Result<LoginStart, AuthError> {
        self.cancel_sign_in().await;
        self.begin_authorization("login").await
    }

    /// Start interactive reauthentication only after silent recovery requires it.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn begin_reauthenticate(&self) -> Result<LoginStart, AuthError> {
        self.begin_authorization("select_account").await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn begin_authorization(&self, prompt: &str) -> Result<LoginStart, AuthError> {
        let attempt_id = uuid::Uuid::new_v4();
        let verifier = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let state = uuid::Uuid::new_v4().simple().to_string();
        let challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (callback_tx, callback_rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            if pending.is_some() {
                return Err(AuthError::new(
                    "auth_in_progress",
                    "A entrada Microsoft já está em andamento.",
                ));
            }
            *pending = Some(PendingLogin {
                attempt_id,
                verifier,
                state: state.clone(),
                callback_tx: Some(callback_tx),
                callback_rx: Some(callback_rx),
                expires_at: Instant::now() + CALLBACK_TTL,
                cancel_tx,
                cancel_rx: cancel_rx.clone(),
            });
        }

        let auth_config = self.current_auth_config();
        let browser_url = authorize_url(&auth_config, &challenge, &state, prompt);
        let mut refresh_state = self.tokens.refresh_lock.lock().await;
        self.tokens.by_scope.write().await.clear();
        *refresh_state = None;
        drop(refresh_state);

        if *cancel_rx.borrow() {
            self.clear_pending_login(attempt_id).await;
            return Err(auth_cancelled());
        }

        Ok(LoginStart {
            browser_url,
            user_code: String::new(),
            verification_uri: String::new(),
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

    // Only confirmed OAuth interaction requirements make this flag persistent.
    // Explicit session recovery clears it after refreshing both Teams audiences.
    pub fn clear_reauth_required(&self) {
        if self.tokens.reauth.required.swap(false, Ordering::AcqRel) {
            let _ = self.tokens.reauth.tx.send(false);
        }
    }

    /// Deliver the native navigation callback to the one active login attempt.
    /// The waiter validates redirect, state and expiry before exchanging its code.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn submit_sign_in_callback(&self, callback: String) -> Result<(), AuthError> {
        let mut pending = self.pending.lock().await;
        let login = pending.as_mut().ok_or_else(auth_callback_unexpected)?;
        if !is_nativeclient_callback(&callback) {
            return Err(AuthError::new(
                "auth_callback_invalid",
                "O retorno Microsoft é inválido.",
            ));
        }
        if Instant::now() >= login.expires_at || *login.cancel_rx.borrow() {
            return Err(auth_callback_unexpected());
        }
        login
            .callback_tx
            .take()
            .ok_or_else(auth_callback_unexpected)?
            .send(callback)
            .map_err(|_| auth_callback_unexpected())
    }

    /// Wait for the short-lived WebView's nativeclient callback, then exchange
    /// the one-time authorization code. Cancel/timeout drop the pending receiver.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn complete_sign_in(&self) -> Result<(), AuthError> {
        #[cfg(feature = "dev-profiling")]
        let sign_in_started = Instant::now();
        let (attempt_id, verifier, state, callback_rx, expires_at, mut cancel_rx) = {
            let mut pending = self.pending.lock().await;
            let login = pending.as_mut().ok_or_else(auth_callback_unexpected)?;
            let callback_rx = login.callback_rx.take().ok_or_else(|| {
                AuthError::new(
                    "auth_in_progress",
                    "A entrada Microsoft já está sendo concluída.",
                )
            })?;
            (
                login.attempt_id,
                login.verifier.clone(),
                login.state.clone(),
                callback_rx,
                login.expires_at,
                login.cancel_rx.clone(),
            )
        };
        let operation = async {
            let callback = callback_rx.await.map_err(|_| auth_cancelled())?;
            let code = validated_nativeclient_code(&callback, &state)?;
            self.exchange_authorization_code(&code, &verifier, REDIRECT_URI)
                .await
        };
        let result = if *cancel_rx.borrow() {
            Err(auth_cancelled())
        } else {
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => Err(auth_cancelled()),
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(expires_at)) =>
                    Err(AuthError::new("auth_callback_expired", "O tempo para concluir o login Microsoft expirou. Tente novamente.")),
                result = operation => result,
            }
        };
        self.clear_pending_login(attempt_id).await;
        auth_profile!(
            info,
            stage = "interactive_sign_in_finished",
            outcome = if result.is_ok() { "ok" } else { "error" },
            error_code = result
                .as_ref()
                .err()
                .map(|error| error.code)
                .unwrap_or("none"),
            elapsed_us = sign_in_started.elapsed().as_micros() as u64,
            "interactive authentication flow finished"
        );
        result
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn exchange_authorization_code(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<(), AuthError> {
        #[cfg(feature = "dev-profiling")]
        let request_started = Instant::now();
        let auth_config = self.current_auth_config();
        let response = self
            .http
            .post(self.resolved_token_endpoint())
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", auth_config.client_id),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("code_verifier", verifier),
            ])
            .send_traced()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(_) => {
                auth_profile!(
                    warn,
                    stage = "authorization_code_exchange",
                    outcome = "network_error",
                    elapsed_us = request_started.elapsed().as_micros() as u64,
                    "authorization code exchange request failed"
                );
                return Err(AuthError::new(
                    "auth_exchange_unavailable",
                    "Não foi possível concluir a entrada Microsoft. Verifique a conexão.",
                ));
            }
        };
        let status = response.status();
        auth_profile!(
            debug,
            stage = "authorization_code_exchange_response",
            http_status = status.as_u16(),
            elapsed_us = request_started.elapsed().as_micros() as u64,
            "authorization code exchange response received"
        );
        #[cfg(feature = "dev-profiling")]
        let parse_started = Instant::now();
        let body: TokenResponse = match response.json().await {
            Ok(body) => body,
            Err(_) => {
                auth_profile!(
                    warn,
                    stage = "authorization_code_exchange_parse",
                    outcome = "invalid_response",
                    elapsed_us = parse_started.elapsed().as_micros() as u64,
                    "authorization code exchange response could not be parsed"
                );
                return Err(AuthError::new(
                    "auth_exchange_invalid",
                    "A Microsoft retornou uma resposta de entrada inválida.",
                ));
            }
        };
        if !status.is_success() {
            return Err(authorization_error(
                body.error.as_deref(),
                body.error_description.as_deref(),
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
        self.clear_account_binding().await?;
        self.save_refresh_token(refresh_token).await?;
        self.clear_reauth_required();
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cancel_sign_in(&self) {
        if let Some(pending) = self.pending.lock().await.take() {
            let _ = pending.cancel_tx.send(true);
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn clear_pending_login(&self, attempt_id: uuid::Uuid) {
        let mut pending = self.pending.lock().await;
        if pending
            .as_ref()
            .is_some_and(|item| item.attempt_id == attempt_id)
        {
            pending.take();
        }
    }

    /// Return a short-lived audience-scoped token. Access tokens remain only
    /// in memory; refresh tokens are held by the platform credential store.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn access_token(&self, resource: &str, scope: &str) -> Result<String, AuthError> {
        self.access_token_inner_for_client(resource, scope, false, None, None)
            .await
    }

    /// Force a refresh-token grant for a resource after a service rejects an
    /// otherwise unexpired access token (for example, Teams CAE revocation).
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn refresh_access_token(
        &self,
        resource: &str,
        scope: &str,
    ) -> Result<String, AuthError> {
        self.access_token_inner_for_client(resource, scope, true, None, None)
            .await
    }

    /// Force a refresh-token grant forwarding a `claims` challenge extracted
    /// from an HTTP 401/403 `WWW-Authenticate` header (e.g. CAE IP/Conditional Access).
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn refresh_access_token_with_claims(
        &self,
        resource: &str,
        scope: &str,
        claims: Option<&str>,
    ) -> Result<String, AuthError> {
        self.access_token_inner_for_client(resource, scope, true, claims, None)
            .await
    }

    /// Acquires a token for an application hosted inside the signed-in Teams
    /// client. Microsoft requires the host client and both redirect URIs on
    /// this refresh grant; keep this path separate from ordinary audience
    /// tokens so their cache entries cannot be mixed.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn embedded_app_access_token(
        &self,
        resource: &str,
        scope: &str,
        client_id: &str,
        redirect_uri: &str,
        broker_redirect_uri: &str,
    ) -> Result<String, AuthError> {
        if !is_safe_oauth_value(resource)
            || !is_safe_oauth_value(scope)
            || !is_safe_oauth_value(client_id)
            || !is_safe_oauth_value(redirect_uri)
            || !is_safe_oauth_value(broker_redirect_uri)
        {
            return Err(AuthError::new(
                "auth_nested_app_invalid",
                "A configuração do aplicativo Microsoft incorporado é inválida.",
            ));
        }
        self.access_token_inner_for_client(
            resource,
            scope,
            false,
            None,
            Some(EmbeddedClient {
                client_id,
                redirect_uri,
                broker_redirect_uri,
            }),
        )
        .await
    }

    /// When an authenticated HTTP call receives `401` (or `403` carrying a
    /// `WWW-Authenticate` CAE `claims` challenge), refresh the scoped token once.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    /// A service rejection alone does not prove the refresh token is invalid.
    /// Only the OAuth refresh response (or missing credentials) can require UI.
    pub fn note_unrecovered_auth_status(&self, status: reqwest::StatusCode) {
        if status == reqwest::StatusCode::UNAUTHORIZED
            && let Ok(mut tokens) = self.tokens.by_scope.try_write()
        {
            // The next request must acquire a fresh token, rather than reuse
            // an unexpired token that the service has already rejected.
            tokens.clear();
        }
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn recover_session_silently(&self) -> Result<(), AuthError> {
        self.cancel_sign_in().await;
        self.tokens.by_scope.write().await.clear();
        self.refresh_access_token("https://api.spaces.skype.com", "user_impersonation")
            .await?;
        if self.account_kind() == AccountKind::WorkOrSchool {
            self.refresh_access_token(IC3_RESOURCE, IC3_SCOPE).await?;
        }
        self.clear_reauth_required();
        eprintln!("[auth] silent_session_recovery outcome=ok");
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn access_token_inner_for_client(
        &self,
        resource: &str,
        scope: &str,
        force_refresh: bool,
        claims: Option<&str>,
        embedded_client: Option<EmbeddedClient<'_>>,
    ) -> Result<String, AuthError> {
        #[cfg(feature = "dev-profiling")]
        let token_started = Instant::now();
        let requested_scope = if embedded_client.is_some() {
            format!(
                "{}/.default openid profile offline_access",
                resource.trim_end_matches('/')
            )
        } else {
            refresh_scope(resource, scope)
        };
        let cache_key = embedded_client.map_or_else(
            || requested_scope.clone(),
            |client| format!("embedded:{}:{requested_scope}", client.client_id),
        );
        let force_refresh = force_refresh || claims.is_some();
        if !force_refresh && let Some(token) = self.cached_token(&cache_key).await {
            auth_profile!(
                debug,
                stage = "access_token_cache_lookup",
                outcome = "hit",
                elapsed_us = token_started.elapsed().as_micros() as u64,
                "access token served from memory cache"
            );
            return Ok(token);
        }

        #[cfg(feature = "dev-profiling")]
        let lock_started = Instant::now();
        let mut refresh_backoff = self.tokens.refresh_lock.lock().await;
        auth_profile!(
            debug,
            stage = "access_token_refresh_lock",
            wait_us = lock_started.elapsed().as_micros() as u64,
            "access token refresh lock acquired"
        );
        if !force_refresh && let Some(token) = self.cached_token(&cache_key).await {
            auth_profile!(
                debug,
                stage = "access_token_cache_lookup",
                outcome = "hit_after_lock",
                elapsed_us = token_started.elapsed().as_micros() as u64,
                "access token became available while waiting for refresh lock"
            );
            return Ok(token);
        }
        auth_profile!(
            debug,
            stage = "access_token_cache_lookup",
            outcome = if force_refresh { "forced_miss" } else { "miss" },
            elapsed_us = token_started.elapsed().as_micros() as u64,
            "access token memory cache miss"
        );
        if force_refresh {
            self.tokens.by_scope.write().await.remove(&cache_key);
        }
        if let Some((retry_at, status)) = *refresh_backoff
            && Instant::now() < retry_at
        {
            auth_profile!(
                warn,
                stage = "access_token_refresh_backoff",
                remaining_ms = retry_at
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64,
                http_status = status,
                "access token refresh blocked by backoff"
            );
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
        #[cfg(feature = "dev-profiling")]
        let credential_started = Instant::now();
        let refresh_token = match self.load_refresh_token().await? {
            Some(token) => {
                auth_profile!(
                    debug,
                    stage = "refresh_credential_load",
                    outcome = "present",
                    elapsed_us = credential_started.elapsed().as_micros() as u64,
                    "refresh credential loaded from secure storage"
                );
                token
            }
            None => {
                auth_profile!(
                    warn,
                    stage = "refresh_credential_load",
                    outcome = "missing",
                    elapsed_us = credential_started.elapsed().as_micros() as u64,
                    "refresh credential missing from secure storage"
                );
                self.mark_reauth_required();
                return Err(AuthError::new(
                    "auth_required",
                    "Conecte sua conta Microsoft.",
                ));
            }
        };
        let auth_config = self.current_auth_config();
        let mut form_fields = vec![
            ("grant_type", "refresh_token"),
            (
                "client_id",
                embedded_client.map_or(auth_config.client_id, |client| client.client_id),
            ),
            ("refresh_token", refresh_token.as_str()),
            ("scope", requested_scope.as_str()),
        ];
        if let Some(client) = embedded_client {
            form_fields.extend([
                ("brk_client_id", auth_config.client_id),
                ("redirect_uri", client.redirect_uri),
                ("brk_redirect_uri", client.broker_redirect_uri),
            ]);
        }
        if let Some(claims) = claims.filter(|value| !value.trim().is_empty()) {
            form_fields.push(("claims", claims));
        }
        #[cfg(feature = "dev-profiling")]
        let request_started = Instant::now();
        let response = match self
            .http
            .post(self.resolved_token_endpoint())
            .form(&form_fields)
            .send_traced()
            .await
        {
            Ok(response) => {
                auth_profile!(
                    debug,
                    stage = "refresh_token_http_response",
                    http_status = response.status().as_u16(),
                    elapsed_us = request_started.elapsed().as_micros() as u64,
                    "refresh token endpoint responded"
                );
                response
            }
            Err(_) => {
                auth_profile!(
                    warn,
                    stage = "refresh_token_http_response",
                    outcome = "network_error",
                    elapsed_us = request_started.elapsed().as_micros() as u64,
                    "refresh token endpoint request failed"
                );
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
            auth_profile!(
                warn,
                stage = "refresh_token_rate_limited",
                http_status = status.as_u16(),
                retry_after_seconds = retry_seconds,
                "refresh token endpoint rate limited the client"
            );
            *refresh_backoff = Some((Instant::now() + Duration::from_secs(retry_seconds), 429));
            return Err(AuthError::new(
                "auth_token_rate_limited",
                "A Microsoft limitou as solicitações. Tente novamente em instantes.",
            ));
        }
        #[cfg(feature = "dev-profiling")]
        let parse_started = Instant::now();
        let body: TokenResponse = match response.json().await {
            Ok(body) => {
                auth_profile!(
                    debug,
                    stage = "refresh_token_response_parse",
                    outcome = "ok",
                    elapsed_us = parse_started.elapsed().as_micros() as u64,
                    "refresh token response parsed"
                );
                body
            }
            Err(_) => {
                auth_profile!(
                    warn,
                    stage = "refresh_token_response_parse",
                    outcome = "invalid_response",
                    elapsed_us = parse_started.elapsed().as_micros() as u64,
                    "refresh token response could not be parsed"
                );
                *refresh_backoff = Some((Instant::now() + Duration::from_secs(5), 0));
                return Err(AuthError::new(
                    "auth_token_response_invalid",
                    "A Microsoft retornou uma resposta de token inválida.",
                ));
            }
        };
        *refresh_backoff = None;
        if !status.is_success() {
            auth_profile!(
                warn,
                stage = "refresh_token_grant_finished",
                outcome = "rejected",
                http_status = status.as_u16(),
                elapsed_us = token_started.elapsed().as_micros() as u64,
                "refresh token grant was rejected"
            );
            if body
                .error_description
                .as_deref()
                .is_some_and(|detail| detail.contains("AADSTS53003"))
            {
                // Conditional Access can block token renewal when the required
                // network (for example, the corporate VPN) is unavailable. Keep
                // the session intact, but surface the sign-in banner so the user
                // can recover after restoring access to that network.
                self.mark_reauth_required();
                return Err(AuthError::new(
                    "auth_access_blocked",
                    "A política da organização bloqueou o acesso. Verifique a rede ou a VPN.",
                ));
            }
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
        #[cfg(feature = "dev-profiling")]
        let rotated_refresh_credential = body.refresh_token.is_some();
        if let Some(rotated) = body.refresh_token.filter(|value| !value.is_empty()) {
            if embedded_client.is_none() {
                self.save_refresh_token(rotated).await?;
            }
        }
        let expires_in = body.expires_in.unwrap_or(3600);
        self.cache_token(cache_key, access_token.clone(), expires_in)
            .await;
        auth_profile!(
            info,
            stage = "refresh_token_grant_finished",
            outcome = "ok",
            expires_in_seconds = expires_in,
            rotated_refresh_credential,
            elapsed_us = token_started.elapsed().as_micros() as u64,
            "refresh token grant completed successfully"
        );
        Ok(access_token)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn sign_out(&self) -> Result<(), AuthError> {
        let mut refresh_state = self.tokens.refresh_lock.lock().await;
        // Clear the OS credential before reporting sign-out to the UI.
        self.clear_account_binding().await?;
        self.delete_refresh_token().await?;
        self.tokens.by_scope.write().await.clear();
        *refresh_state = None;
        self.cancel_sign_in().await;
        self.clear_reauth_required();
        Ok(())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn cached_token(&self, scope: &str) -> Option<String> {
        self.tokens
            .by_scope
            .read()
            .await
            .get(scope)
            .filter(|token| token.expires_at > Instant::now())
            .map(|token| token.value.clone())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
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

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    async fn clear_account_binding(&self) -> Result<(), AuthError> {
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.delete_account_id())
            .await
            .map_err(|_| AuthError::new("auth_credential_store", "O cofre seguro não respondeu."))?
            .map_err(|_| {
                AuthError::new(
                    "auth_credential_store",
                    "Não foi possível atualizar a identidade segura da sessão.",
                )
            })
    }
}

impl Default for AuthService {
    fn default() -> Self {
        Self::new()
    }
}

fn auth_cancelled() -> AuthError {
    AuthError::new("auth_cancelled", "A entrada Microsoft foi cancelada.")
}

fn auth_callback_unexpected() -> AuthError {
    AuthError::new(
        "auth_callback_unexpected",
        "A entrada Microsoft expirou. Tente novamente.",
    )
}

fn authorize_url(config: &AccountAuthConfig, challenge: &str, state: &str, prompt: &str) -> String {
    let mut url =
        Url::parse(&config.authorize_endpoint()).expect("fixed Microsoft authorize URL is valid");
    url.query_pairs_mut()
        .append_pair("client_id", config.client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", config.redirect_uri)
        .append_pair("response_mode", "query")
        .append_pair("scope", config.initial_scope)
        .append_pair("prompt", prompt)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    url.into()
}

pub(crate) fn is_nativeclient_callback(target: &str) -> bool {
    Url::parse(target).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("login.microsoftonline.com")
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/common/oauth2/nativeclient"
    })
}

fn validated_nativeclient_code(target: &str, expected_state: &str) -> Result<String, AuthError> {
    if !is_nativeclient_callback(target) {
        return Err(AuthError::new(
            "auth_callback_invalid",
            "O retorno Microsoft é inválido.",
        ));
    }
    let callback = Url::parse(target).map_err(|_| auth_callback_unexpected())?;
    let query = callback
        .query_pairs()
        .into_owned()
        .collect::<HashMap<_, _>>();
    if query.get("state").map(String::as_str) != Some(expected_state) {
        return Err(AuthError::new(
            "auth_callback_state",
            "Não foi possível validar o retorno da Microsoft. Tente novamente.",
        ));
    }
    if let Some(error) = query.get("error") {
        return Err(authorization_error(
            Some(error),
            query.get("error_description").map(String::as_str),
        ));
    }
    query
        .get("code")
        .filter(|code| !code.is_empty())
        .cloned()
        .ok_or_else(|| {
            AuthError::new(
                "auth_callback_code_missing",
                "A Microsoft não retornou o código de autorização.",
            )
        })
}

fn authorization_error(code: Option<&str>, description: Option<&str>) -> AuthError {
    let code = code.unwrap_or("authorization_rejected");
    let detail = description
        .map(sanitize_auth_error_detail)
        .filter(|detail| !detail.is_empty());
    AuthError::new(
        "auth_authorization_rejected",
        detail.map_or_else(
            || format!("A Microsoft recusou a autorização ({code})."),
            |detail| format!("A Microsoft recusou a autorização ({code}): {detail}"),
        ),
    )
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
    if description.is_some_and(|detail| detail.contains("AADSTS53003")) {
        return false;
    }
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

fn refresh_scope(resource: &str, scope: &str) -> String {
    let resource = resource.trim_end_matches('/');
    let requested = if resource.eq_ignore_ascii_case("https://graph.microsoft.com")
        && scope.eq_ignore_ascii_case(GRAPH_CUSTOM_EMOJI_SCOPE)
    {
        format!("{resource}/{GRAPH_CUSTOM_EMOJI_SCOPE}")
    } else if resource.eq_ignore_ascii_case("https://graph.microsoft.com")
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

fn is_safe_oauth_value(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 2048 && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[derive(Default)]
    struct MemoryRefreshTokenStore {
        refresh_token: std::sync::Mutex<Option<String>>,
        account_id: std::sync::Mutex<Option<String>>,
    }

    impl RefreshTokenStore for MemoryRefreshTokenStore {
        fn load(&self) -> Result<Option<String>, ()> {
            Ok(self
                .refresh_token
                .lock()
                .expect("memory store lock")
                .clone())
        }

        fn save(&self, value: &str) -> Result<(), ()> {
            *self.refresh_token.lock().expect("memory store lock") = Some(value.to_owned());
            Ok(())
        }

        fn delete(&self) -> Result<(), ()> {
            self.refresh_token.lock().expect("memory store lock").take();
            Ok(())
        }

        fn load_account_id(&self) -> Result<Option<String>, ()> {
            Ok(self.account_id.lock().expect("memory store lock").clone())
        }

        fn save_account_id(&self, value: &str) -> Result<(), ()> {
            *self.account_id.lock().expect("memory store lock") = Some(value.to_owned());
            Ok(())
        }

        fn delete_account_id(&self) -> Result<(), ()> {
            self.account_id.lock().expect("memory store lock").take();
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
    async fn authorization_code_pkce_callback_persists_only_refresh_token() {
        let (endpoint, server) = mock_token_endpoint(
            "200 OK",
            r#"{"access_token":"auth-code-token","refresh_token":"test-refresh-token","expires_in":3600}"#,
        )
        .await;
        let credentials = Arc::new(MemoryRefreshTokenStore::default());
        let auth = AuthService::with_dependencies(credentials.clone(), endpoint);

        let login = auth.begin_sign_in().await.expect("begin sign-in");
        assert!(login.user_code.is_empty());
        assert!(login.verification_uri.is_empty());
        let authorize = Url::parse(&login.browser_url).expect("Microsoft authorize URL");
        let authorize_fields = authorize
            .query_pairs()
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(
            authorize_fields.get("client_id").map(String::as_str),
            Some(CLIENT_ID)
        );
        assert_eq!(
            authorize_fields.get("scope").map(String::as_str),
            Some(INITIAL_SCOPE)
        );
        assert_eq!(
            authorize_fields.get("prompt").map(String::as_str),
            Some("consent")
        );
        assert_eq!(
            authorize_fields.get("response_type").map(String::as_str),
            Some("code")
        );
        assert_eq!(
            authorize_fields
                .get("code_challenge_method")
                .map(String::as_str),
            Some("S256")
        );
        assert!(!authorize_fields.get("code_challenge").unwrap().is_empty());
        let redirect_uri = authorize_fields.get("redirect_uri").unwrap();
        assert_eq!(redirect_uri, REDIRECT_URI);
        let state = authorize_fields.get("state").unwrap().clone();
        let verifier = auth
            .pending
            .lock()
            .await
            .as_ref()
            .expect("pending login")
            .verifier
            .clone();

        let completion_auth = auth.clone();
        let completion = tokio::spawn(async move { completion_auth.complete_sign_in().await });
        auth.submit_sign_in_callback(format!("{REDIRECT_URI}?code=one-time-code&state={state}"))
            .await
            .expect("deliver nativeclient callback");
        completion
            .await
            .expect("callback task joins")
            .expect("exchange authorization code");

        let token_request = server.await.expect("mock token endpoint completes");
        let (token_headers, token_body) = token_request
            .split_once("\r\n\r\n")
            .expect("token HTTP body");
        assert!(token_headers.starts_with("POST /token HTTP/1.1"));
        let token_fields = url::form_urlencoded::parse(token_body.as_bytes())
            .into_owned()
            .collect::<HashMap<_, _>>();
        assert_eq!(
            token_fields.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            token_fields.get("code").map(String::as_str),
            Some("one-time-code")
        );
        assert_eq!(
            token_fields.get("client_id").map(String::as_str),
            Some(CLIENT_ID)
        );
        assert_eq!(
            token_fields.get("redirect_uri").map(String::as_str),
            Some(redirect_uri.as_str())
        );
        assert_eq!(
            token_fields.get("code_verifier").map(String::as_str),
            Some(verifier.as_str())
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
    fn authorization_code_uses_teams_client_and_initial_scope() {
        assert_eq!(CLIENT_ID, "1fec8e78-bce4-4aaf-ab1b-5451cc387264");
        assert_eq!(
            INITIAL_SCOPE,
            "https://api.spaces.skype.com/.default https://graph.microsoft.com/TeamworkCustomEmoji.Read offline_access"
        );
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
            refresh_scope("https://graph.microsoft.com/", GRAPH_CUSTOM_EMOJI_SCOPE),
            "https://graph.microsoft.com/TeamworkCustomEmoji.Read offline_access"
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
            r#"{"error":"interaction_required","error_description":"AADSTS50076: Multifactor authentication is required."}"#,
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
            .expect_err("MFA requirement returns auth_required");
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
