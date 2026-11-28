use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use keyring::Entry;
use serde_json::Value;
use session::{App, BoxFuture, Scope, Session, SessionConfig, TokenProvider};
use sha2::Digest as _;
use tokio::sync::{Mutex, RwLock};
use url::Url;

use crate::{
    errors::AppError,
    infrastructure::remote::{CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE},
};

const CLIENT_ID: &str = "1fec8e78-bce4-4aaf-ab1b-5451cc387264";
const TENANT: &str = "common";
const ADMIN_CONSENT_TENANT: &str = "organizations";
const REDIRECT_URI: &str = "https://login.microsoftonline.com/common/oauth2/nativeclient";
const INITIAL_SCOPE: &str = "https://api.spaces.skype.com/.default offline_access";
// Request Graph permissions in a separate authorization round. Microsoft Entra
// rejects a request that mixes these delegated scopes with the Teams `/.default`
// scope used by the chat service.
const GRAPH_FEATURE_SCOPE: &str = "https://graph.microsoft.com/Calendars.ReadWrite https://graph.microsoft.com/MailboxSettings.Read https://graph.microsoft.com/OnlineMeetings.ReadWrite https://graph.microsoft.com/OnlineMeetingArtifact.Read.All https://graph.microsoft.com/OnlineMeetingTranscript.Read.All";
const CREDENTIAL_SERVICE: &str = "com.superiorteams.app";
const CREDENTIAL_USER: &str = "microsoft.refresh-token";
const LOGIN_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
pub struct AuthService {
    pending: Arc<Mutex<Option<PendingLogin>>>,
    sign_in_error: Arc<Mutex<Option<AppError>>>,
    session: Arc<Mutex<Option<Session>>>,
    account_operation_lock: Arc<Mutex<()>>,
    saved_session: Arc<RwLock<Option<bool>>>,
    http: reqwest::Client,
    tokens: Arc<CachedTokens>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub authenticated: bool,
    pub can_sign_in: bool,
    pub sign_in_pending: bool,
    pub sign_in_error: Option<AppError>,
}

#[derive(Clone)]
pub struct LoginStart {
    pub authorize_url: String,
}

struct PendingLogin {
    verifier: String,
    state: String,
    created_at: u64,
    admin_consent: bool,
}

#[derive(Default)]
struct CachedTokens {
    by_scope: RwLock<HashMap<String, CachedToken>>,
    refresh_lock: Mutex<Option<(Instant, u16)>>,
}

struct CachedToken {
    token: String,
    expires_at: Instant,
}

struct MicrosoftTokenProvider {
    http: reqwest::Client,
    tokens: Arc<CachedTokens>,
    saved_session: Arc<RwLock<Option<bool>>>,
}

#[derive(serde::Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
}

impl AuthService {
    pub fn new() -> Self {
        Self {
            pending: Arc::new(Mutex::new(None)),
            sign_in_error: Arc::new(Mutex::new(None)),
            session: Arc::new(Mutex::new(None)),
            account_operation_lock: Arc::new(Mutex::new(())),
            saved_session: Arc::new(RwLock::new(None)),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            tokens: Arc::new(CachedTokens::default()),
        }
    }

    pub async fn status(&self) -> Result<AuthStatus, AppError> {
        let authenticated = self.has_saved_session().await?;
        let pending = self.pending.lock().await;
        Ok(AuthStatus {
            authenticated,
            can_sign_in: true,
            sign_in_pending: pending.is_some(),
            sign_in_error: self.sign_in_error.lock().await.take(),
        })
    }

    pub async fn has_saved_session(&self) -> Result<bool, AppError> {
        let mut saved_session = self.saved_session.write().await;
        if let Some(authenticated) = *saved_session {
            return Ok(authenticated);
        }
        let refresh_token = load_refresh_token().await?;
        let authenticated = refresh_token.is_some();
        *saved_session = Some(authenticated);
        Ok(authenticated)
    }

    /// Starts the same native-client OAuth + PKCE route used by Better Teams.
    /// The caller renders the returned Microsoft URL in an in-app WebView.
    pub async fn begin_sign_in(&self) -> Result<LoginStart, AppError> {
        let _account_operation = self.account_operation_lock.lock().await;
        self.begin_authorization(INITIAL_SCOPE, true, false).await
    }

    /// Requests the delegated Graph scopes used by the calendar and meeting
    /// features without replacing the existing Teams sign-in flow.
    pub async fn begin_meeting_calendar_consent(&self) -> Result<LoginStart, AppError> {
        let _account_operation = self.account_operation_lock.lock().await;
        if !self.has_saved_session().await? {
            return Err(auth_required());
        }
        self.begin_authorization(GRAPH_FEATURE_SCOPE, false, true).await
    }

    async fn begin_authorization(
        &self,
        scope: &str,
        reset_session: bool,
        admin_consent: bool,
    ) -> Result<LoginStart, AppError> {
        let verifier = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let state = uuid::Uuid::new_v4().simple().to_string();
        let challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
        let authorize_url = if admin_consent {
            admin_consent_url(&state, scope)
        } else {
            authorize_url(&challenge, &state, scope)
        };
        *self.pending.lock().await = Some(PendingLogin {
            verifier: if admin_consent { String::new() } else { verifier },
            state,
            created_at: now_secs(),
            admin_consent,
        });
        *self.sign_in_error.lock().await = None;
        if reset_session {
            *self.session.lock().await = None;
            self.tokens.by_scope.write().await.clear();
        }
        Ok(LoginStart { authorize_url })
    }

    /// Forces token acquisition for the Graph permissions requested by the
    /// calendar and meeting consent screen. The tokens remain in Rust memory.
    pub async fn validate_meeting_calendar_permissions(&self) -> Result<(), AppError> {
        for scope in [
            "Calendars.ReadWrite",
            "MailboxSettings.Read",
            "OnlineMeetings.ReadWrite",
            "OnlineMeetingArtifact.Read.All",
            "OnlineMeetingTranscript.Read.All",
        ] {
            self.delegated_access_token("https://graph.microsoft.com", scope)
                .await
                .map_err(|_| {
                    AppError::new(
                        "graph_scope_unavailable",
                        format!(
                            "A Microsoft ainda não liberou {scope} para esta conta. Se a organização exigir aprovação, peça ao administrador do Microsoft 365 para aprovar o Superior Teams."
                        ),
                    )
                })?;
        }
        Ok(())
    }

    pub async fn cancel_sign_in(&self, user_cancelled: bool) {
        let was_pending = self.pending.lock().await.take().is_some();
        if was_pending && user_cancelled {
            *self.sign_in_error.lock().await = Some(AppError::new(
                "auth_cancelled",
                "A entrada Microsoft foi cancelada.",
            ));
        }
    }

    /// Completes a Microsoft nativeclient callback. Authorization-code and
    /// refresh tokens remain in Rust; only the refresh token is persisted in
    /// the operating-system credential store.
    pub async fn complete_sign_in(&self, callback: &str) -> Result<(), AppError> {
        let _account_operation = self.account_operation_lock.lock().await;
        let result = self.exchange_authorization_code(callback).await;
        match result {
            Ok(()) => {
                *self.pending.lock().await = None;
                *self.session.lock().await = None;
                self.tokens.by_scope.write().await.clear();
                *self.sign_in_error.lock().await = None;
                Ok(())
            }
            Err(error) => {
                *self.pending.lock().await = None;
                *self.sign_in_error.lock().await = Some(error.clone());
                Err(error)
            }
        }
    }

    pub async fn complete_authorization_callback(&self, callback: &str) -> Result<(), AppError> {
        if self.pending.lock().await.as_ref().is_some_and(|pending| pending.admin_consent) {
            self.complete_admin_consent(callback).await
        } else {
            self.complete_sign_in(callback).await
        }
    }

    async fn complete_admin_consent(&self, callback: &str) -> Result<(), AppError> {
        let _account_operation = self.account_operation_lock.lock().await;
        let pending = self.pending.lock().await.take().ok_or_else(|| {
            AppError::new("auth_callback_unexpected", "A solicitação de aprovação Microsoft expirou.")
        })?;
        let result = (|| {
            if !pending.admin_consent || now_secs().saturating_sub(pending.created_at) > LOGIN_TTL.as_secs() {
                return Err(AppError::new("auth_callback_expired", "A solicitação de aprovação Microsoft expirou."));
            }
            let url = Url::parse(callback).map_err(|_| AppError::new("auth_callback_invalid", "O retorno da aprovação Microsoft é inválido."))?;
            if !is_microsoft_callback(&url) {
                return Err(AppError::new("auth_callback_invalid", "O retorno não veio da Microsoft."));
            }
            let pairs = url.query_pairs().into_owned().collect::<HashMap<_, _>>();
            if pairs.get("state").map(String::as_str) != Some(pending.state.as_str()) {
                return Err(AppError::new("auth_callback_state", "Não foi possível validar a aprovação Microsoft."));
            }
            if let Some(error) = pairs.get("error") {
                let detail = pairs.get("error_description").map(String::as_str).unwrap_or_default();
                let detail = detail.chars().take(240).collect::<String>();
                return Err(AppError::new(
                    "graph_admin_consent_denied",
                    format!("A Microsoft não aprovou as permissões de reuniões e agenda ({error}). Peça a um administrador do Microsoft 365 para aprovar o Superior Teams. {detail}"),
                ));
            }
            if !pairs.get("admin_consent").is_some_and(|value| value.eq_ignore_ascii_case("true")) {
                return Err(AppError::new("graph_admin_consent_denied", "A Microsoft não confirmou a aprovação das permissões. Peça a um administrador do Microsoft 365 para aprovar o Superior Teams."));
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                *self.session.lock().await = None;
                self.tokens.by_scope.write().await.clear();
                *self.sign_in_error.lock().await = None;
                Ok(())
            }
            Err(error) => {
                *self.sign_in_error.lock().await = Some(error.clone());
                Err(error)
            }
        }
    }

    async fn exchange_authorization_code(&self, callback: &str) -> Result<(), AppError> {
        let pending = self.pending.lock().await.take().ok_or_else(|| {
            AppError::new(
                "auth_callback_unexpected",
                "A entrada Microsoft expirou. Tente novamente.",
            )
        })?;
        if now_secs().saturating_sub(pending.created_at) > LOGIN_TTL.as_secs() {
            return Err(AppError::new(
                "auth_callback_expired",
                "A entrada Microsoft expirou. Tente novamente.",
            ));
        }
        let code = validated_callback_code(callback, &pending.state)?;
        let response = self.http
            .post(token_url())
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", REDIRECT_URI),
                ("client_id", CLIENT_ID),
                ("code_verifier", pending.verifier.as_str()),
            ])
            .send().await
            .map_err(|_| AppError::new("auth_exchange_unavailable", "Não foi possível concluir a entrada Microsoft. Verifique a conexão e tente novamente."))?;
        let status = response.status();
        let payload: TokenResponse = response.json().await.map_err(|_| {
            AppError::new(
                "auth_exchange_invalid",
                "A Microsoft retornou uma resposta de entrada inválida.",
            )
        })?;
        if !status.is_success() {
            let code = payload.error.unwrap_or_else(|| "exchange_failed".into());
            return Err(AppError::new(
                "auth_exchange_rejected",
                format!("A Microsoft recusou a entrada ({code}). Tente novamente."),
            ));
        }
        let refresh_token = payload
            .refresh_token
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "auth_refresh_token_missing",
                    "A Microsoft não forneceu uma sessão renovável. Tente entrar novamente.",
                )
            })?;
        save_refresh_token(refresh_token).await?;
        *self.saved_session.write().await = Some(true);
        Ok(())
    }

    pub async fn validate_chat_session(&self) -> Result<(), AppError> {
        let scope = Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE);
        self.session()
            .await?
            .run_with_token(
                App::Teams,
                &scope,
                "return true;",
                &serde_json::json!({}),
                true,
            )
            .await
            .map(|_| ())
            .map_err(map_session_error)
    }

    pub async fn session(&self) -> Result<Session, AppError> {
        // Most API calls arrive after startup has already created this session.
        // Check it before touching the OS credential store: doing the reverse
        // caused a synchronous Keychain lookup on every Graph/Trouter request.
        if let Some(session) = self.session.lock().await.as_ref().cloned() {
            return Ok(session);
        }
        if !self.has_saved_session().await? {
            return Err(auth_required());
        }
        let mut active = self.session.lock().await;
        if let Some(session) = active.as_ref() {
            return Ok(session.clone());
        }
        let provider = Arc::new(MicrosoftTokenProvider {
            http: self.http.clone(),
            tokens: self.tokens.clone(),
            saved_session: self.saved_session.clone(),
        });
        let session = Session::with_token_provider(provider, SessionConfig::for_app());
        *active = Some(session.clone());
        Ok(session)
    }

    /// Acquires a short-lived scoped Microsoft access token through the same
    /// in-memory provider used by the Teams session. Tokens are never persisted.
    pub async fn delegated_access_token(
        &self,
        resource: &'static str,
        scope_name: &'static str,
    ) -> Result<String, AppError> {
        let provider = MicrosoftTokenProvider {
            http: self.http.clone(),
            tokens: self.tokens.clone(),
            saved_session: self.saved_session.clone(),
        };
        provider
            .access_token(&Scope::new(resource, scope_name), false)
            .await
            .map_err(map_session_error)
    }

    /// Ends this app's Microsoft session and clears all in-memory token state.
    /// Microsoft tenant consent and operating-system device permissions are
    /// managed outside this app and are intentionally left untouched.
    pub async fn sign_out(&self) -> Result<(), AppError> {
        let _account_operation = self.account_operation_lock.lock().await;
        let mut refresh_state = self.tokens.refresh_lock.lock().await;

        // Delete the durable credential before changing the in-memory state so
        // a keychain failure does not leave the UI claiming the user is signed out.
        delete_refresh_token().await?;

        self.tokens.by_scope.write().await.clear();
        *refresh_state = None;
        *self.session.lock().await = None;
        *self.pending.lock().await = None;
        *self.sign_in_error.lock().await = None;
        *self.saved_session.write().await = Some(false);
        Ok(())
    }
}

impl TokenProvider for MicrosoftTokenProvider {
    fn access_token<'a>(
        &'a self,
        scope: &'a Scope,
        force_refresh: bool,
    ) -> BoxFuture<'a, session::Result<String>> {
        Box::pin(async move {
            let requested_scope = refresh_scope(scope);
            let key = requested_scope.clone();
            if !force_refresh {
                if let Some(token) = self.cached(&key).await {
                    return Ok(token);
                }
            }
            let mut refresh_backoff = self.tokens.refresh_lock.lock().await;
            if !force_refresh {
                if let Some(token) = self.cached(&key).await {
                    return Ok(token);
                }
            }
            if let Some((until, status)) = *refresh_backoff
                && Instant::now() < until
            {
                return Err(session::Error::api(status, &token_url(), serde_json::Value::Null));
            }
            let mut saved_session = self.saved_session.write().await;
            if *saved_session == Some(false) {
                return Err(session::Error::LoginRequired("sign in required".into()));
            }
            let refresh_token = match load_refresh_token().await {
                Ok(refresh_token) => {
                    *saved_session = Some(refresh_token.is_some());
                    refresh_token
                }
                Err(_) => {
                    return Err(session::Error::LoginRequired(
                        "secure credential unavailable".into(),
                    ));
                }
            }
            .ok_or_else(|| session::Error::LoginRequired("sign in required".into()))?;
            drop(saved_session);
            let response = match self
                .http
                .post(token_url())
                .form(&[
                    ("grant_type", "refresh_token"),
                    ("client_id", CLIENT_ID),
                    ("refresh_token", refresh_token.as_str()),
                    ("scope", requested_scope.as_str()),
                ])
                .send()
                .await
            {
                Ok(response) => response,
                Err(_) => {
                    *refresh_backoff = Some((Instant::now() + Duration::from_secs(5), 0));
                    return Err(token_endpoint_unavailable());
                }
            };
            let status = response.status();
            if status.is_server_error() {
                *refresh_backoff = Some((Instant::now() + Duration::from_secs(5), 0));
                return Err(token_endpoint_unavailable());
            }
            if status.as_u16() == 429 {
                let retry_seconds = response.headers().get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(30).clamp(1, 900);
                *refresh_backoff = Some((Instant::now() + Duration::from_secs(retry_seconds), 429));
                return Err(session::Error::api(429, &token_url(), serde_json::Value::Null));
            }
            let payload: TokenResponse =
                response
                    .json()
                    .await
                    .map_err(|_| {
                        *refresh_backoff = Some((Instant::now() + Duration::from_secs(5), 0));
                        token_endpoint_unavailable()
                    })?;
            *refresh_backoff = None;
            if !status.is_success() {
                let oauth_error = payload
                    .error
                    .clone()
                    .unwrap_or_else(|| format!("http-{}", status.as_u16()));
                if oauth_error == "invalid_grant" {
                    let _ = delete_refresh_token().await;
                    *self.saved_session.write().await = Some(false);
                    self.tokens.by_scope.write().await.clear();
                    return Err(session::Error::LoginRequired(
                        "stored Microsoft session expired".into(),
                    ));
                }
                return Err(session::Error::NoFreshToken {
                    scope: scope.to_string(),
                    detail: format!(" (Microsoft token grant rejected: {oauth_error})"),
                });
            }
            let access_token = payload
                .access_token
                .filter(|token| !token.is_empty())
                .ok_or_else(|| session::Error::NoFreshToken {
                    scope: scope.to_string(),
                    detail: " (Microsoft response has no access token)".into(),
                })?;
            if let Some(rotated) = payload.refresh_token.filter(|token| !token.is_empty()) {
                save_refresh_token(rotated)
                    .await
                    .map_err(|_| session::Error::NoFreshToken {
                        scope: scope.to_string(),
                        detail: " (could not update secure credential)".into(),
                    })?;
                *self.saved_session.write().await = Some(true);
            }
            let expires_in = payload.expires_in.unwrap_or(3600);
            let usable_for = Duration::from_secs(expires_in.saturating_sub(120).max(30));
            self.tokens.by_scope.write().await.insert(
                key,
                CachedToken {
                    token: access_token.clone(),
                    expires_at: Instant::now() + usable_for,
                },
            );
            Ok(access_token)
        })
    }
}

impl MicrosoftTokenProvider {
    async fn cached(&self, key: &str) -> Option<String> {
        self.tokens
            .by_scope
            .read()
            .await
            .get(key)
            .filter(|cached| cached.expires_at > Instant::now())
            .map(|cached| cached.token.clone())
    }
}

pub fn is_microsoft_callback(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("login.microsoftonline.com"))
        && url
            .path()
            .eq_ignore_ascii_case("/common/oauth2/nativeclient")
}

fn authorize_url(challenge: &str, state: &str, scope: &str) -> String {
    let mut url = Url::parse(&format!(
        "https://login.microsoftonline.com/{TENANT}/oauth2/v2.0/authorize"
    ))
    .expect("fixed Microsoft authorize URL is valid");
    url.query_pairs_mut()
        .append_pair("client_id", CLIENT_ID)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("response_mode", "query")
        .append_pair("scope", scope)
        .append_pair("prompt", "consent")
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    url.into()
}

fn admin_consent_url(state: &str, scope: &str) -> String {
    let mut url = Url::parse(&format!(
        "https://login.microsoftonline.com/{ADMIN_CONSENT_TENANT}/v2.0/adminconsent"
    ))
    .expect("fixed Microsoft admin-consent URL is valid");
    url.query_pairs_mut()
        .append_pair("client_id", CLIENT_ID)
        .append_pair("scope", scope)
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("state", state);
    url.into()
}

fn token_url() -> String {
    format!("https://login.microsoftonline.com/{TENANT}/oauth2/v2.0/token")
}

/// Better Teams obtains resource tokens with `/.default` from grants made
/// during its embedded Teams sign-in. This includes the Teams unified
/// presence audience; requesting its `user_impersonation` scope directly is
/// rejected for this first-party client. Unknown resources keep their explicit
/// requested scope.
fn refresh_scope(scope: &Scope) -> String {
    let resource = scope.resource.trim_end_matches('/');
    let requested = if resource.eq_ignore_ascii_case("https://graph.microsoft.com") {
        let permission = match scope.name.as_ref() {
            "Calendars.ReadBasic" | "Calendars.Read" | "Calendars.ReadWrite" => {
                "Calendars.ReadWrite"
            }
            "OnlineMeetings.Read" | "OnlineMeetings.ReadWrite" => "OnlineMeetings.ReadWrite",
            "MailboxSettings.Read"
            | "OnlineMeetingArtifact.Read.All"
            | "OnlineMeetingTranscript.Read.All" => scope.name.as_ref(),
            _ => return format!("{resource}/.default offline_access"),
        };
        format!("{resource}/{permission}")
    } else if resource.eq_ignore_ascii_case(CHAT_SERVICE_RESOURCE)
        || resource.eq_ignore_ascii_case("https://presence.teams.microsoft.com")
        || resource.eq_ignore_ascii_case("https://api.spaces.skype.com")
    {
        format!("{resource}/.default")
    } else {
        format!("{resource}/{}", scope.name)
    };
    format!("{requested} offline_access")
}

fn parse_callback(callback: &str) -> Result<(String, String), AppError> {
    let url = Url::parse(callback).map_err(|_| {
        AppError::new(
            "auth_callback_invalid",
            "O retorno da Microsoft é inválido.",
        )
    })?;
    if !is_microsoft_callback(&url) {
        return Err(AppError::new(
            "auth_callback_invalid",
            "O retorno não veio do endereço de entrada da Microsoft.",
        ));
    }
    let pairs = url.query_pairs().into_owned().collect::<HashMap<_, _>>();
    if let Some(error) = pairs.get("error") {
        return Err(AppError::new(
            "auth_callback_denied",
            format!("A Microsoft não concluiu a entrada ({error})."),
        ));
    }
    let code = pairs
        .get("code")
        .filter(|code| !code.is_empty())
        .cloned()
        .ok_or_else(|| {
            AppError::new(
                "auth_callback_code_missing",
                "A Microsoft não retornou um código de entrada.",
            )
        })?;
    let state = pairs
        .get("state")
        .filter(|state| !state.is_empty())
        .cloned()
        .ok_or_else(|| {
            AppError::new(
                "auth_callback_state_missing",
                "A Microsoft não retornou o identificador de validação da entrada.",
            )
        })?;
    Ok((code, state))
}

fn validated_callback_code(callback: &str, expected_state: &str) -> Result<String, AppError> {
    let (code, callback_state) = parse_callback(callback)?;
    if callback_state != expected_state {
        return Err(AppError::new(
            "auth_callback_state",
            "Não foi possível validar o retorno da Microsoft. Tente novamente.",
        ));
    }
    Ok(code)
}

fn entry() -> Result<Entry, AppError> {
    Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER).map_err(|_| {
        AppError::new(
            "secure_storage_unavailable",
            "O cofre seguro do sistema não está disponível.",
        )
    })
}

async fn load_refresh_token() -> Result<Option<String>, AppError> {
    let result = tokio::task::spawn_blocking(|| match entry()?.get_password() {
        Ok(token) if !token.is_empty() => Ok(Some(token)),
        Ok(_) => Ok(None),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err(AppError::new(
            "secure_storage_unavailable",
            "Não foi possível acessar a sessão Microsoft no cofre seguro do sistema.",
        )),
    })
    .await
    .map_err(|_| {
        AppError::new(
            "secure_storage_unavailable",
            "Não foi possível acessar a sessão Microsoft.",
        )
    })?;
    result
}

fn auth_required() -> AppError {
    AppError::new(
        "auth_required",
        "Entre na sua conta Microsoft para continuar.",
    )
}

async fn save_refresh_token(token: String) -> Result<(), AppError> {
    tokio::task::spawn_blocking(move || {
        entry()?.set_password(&token).map_err(|_| {
            AppError::new(
                "secure_storage_write_failed",
                "Não foi possível salvar a sessão no cofre seguro do sistema.",
            )
        })
    })
    .await
    .map_err(|_| {
        AppError::new(
            "secure_storage_write_failed",
            "Não foi possível salvar a sessão Microsoft.",
        )
    })?
}

async fn delete_refresh_token() -> Result<(), AppError> {
    tokio::task::spawn_blocking(|| match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(AppError::new(
            "secure_storage_write_failed",
            "Não foi possível remover a sessão Microsoft do cofre seguro.",
        )),
    })
    .await
    .map_err(|_| {
        AppError::new(
            "secure_storage_write_failed",
            "Não foi possível remover a sessão Microsoft.",
        )
    })?
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn token_endpoint_unavailable() -> session::Error {
    session::Error::api(0, &token_url(), serde_json::Value::Null)
}

pub fn map_session_error(error: session::Error) -> AppError {
    match error {
        session::Error::LoginRequired(_) | session::Error::NoFreshToken { .. } => AppError::new(
            "auth_required",
            "A sessão Microsoft expirou ou não autorizou este serviço. Entre novamente para continuar.",
        ),
        session::Error::Api { status: 0, .. } => AppError::new(
            "microsoft_unavailable",
            "Não foi possível conectar aos serviços Microsoft.",
        ),
        session::Error::Api { status: 401, .. } => AppError::new(
            "auth_required",
            "A sessão Microsoft expirou. Entre novamente para continuar.",
        ),
        error @ session::Error::Api { status: 403, .. } => graph_forbidden_error(error, None),
        session::Error::Api { status: 429, .. } => AppError::new(
            "microsoft_throttled",
            "A Microsoft limitou as solicitações. Tente novamente em instantes.",
        ),
        other => AppError::new("microsoft_request_failed", other.to_string()),
    }
}

pub fn map_graph_session_error(error: session::Error, scope: &str) -> AppError {
    match error {
        session::Error::LoginRequired(_) | session::Error::NoFreshToken { .. } => AppError::new(
            "auth_required",
            format!(
                "Não foi possível obter a autorização Microsoft necessária para {scope}. Entre novamente para continuar."
            ),
        ),
        error @ session::Error::Api { status: 403, .. } => {
            graph_forbidden_error(error, Some(scope))
        }
        other => map_session_error(other),
    }
}

fn graph_forbidden_error(error: session::Error, scope: Option<&str>) -> AppError {
    let session::Error::Api { message, body, .. } = error else {
        return AppError::new(
            "graph_forbidden",
            "O Microsoft Graph recusou esta operação (HTTP 403).",
        );
    };

    let graph_error = body.get("error").unwrap_or(&body);
    let code = graph_error.get("code").and_then(serde_json::Value::as_str);
    let detail = graph_error
        .get("message")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(&message);
    let inner = graph_error
        .get("innerError")
        .or_else(|| graph_error.get("innererror"));
    let request_id = inner
        .and_then(|value| value.get("request-id"))
        .or_else(|| inner.and_then(|value| value.get("requestId")))
        .and_then(serde_json::Value::as_str);
    let detail = detail.chars().take(320).collect::<String>();

    let mut explanation = String::from("O Microsoft Graph recusou esta operação (HTTP 403).");
    if let Some(scope) = scope {
        explanation.push_str(&format!(" Escopo solicitado: {scope}."));
    }
    if let Some(code) = code.filter(|value| !value.trim().is_empty()) {
        explanation.push_str(&format!(" Código Graph: {code}."));
    }
    if !detail.eq_ignore_ascii_case("forbidden") {
        explanation.push_str(&format!(" Detalhe Graph: {detail}"));
    } else {
        explanation
            .push_str(" O Graph retornou apenas ‘Forbidden’, sem explicar a política aplicada.");
    }
    if let Some(request_id) = request_id.filter(|value| !value.trim().is_empty()) {
        explanation.push_str(&format!(" Request ID: {request_id}."));
    }

    AppError::new("graph_forbidden", explanation)
}

pub fn map_teams_session_error(error: session::Error) -> AppError {
    map_session_error(error)
}

pub fn ensure_teams_http_success(status: u16, operation: &str) -> Result<(), AppError> {
    match status {
        200..=299 => Ok(()),
        401 => Err(AppError::new(
            "auth_required",
            "A sessão Microsoft expirou. Entre novamente para continuar.",
        )),
        403 => Err(AppError::new(
            "teams_forbidden",
            format!("O Teams não permitiu {operation} com esta conta."),
        )),
        429 => Err(AppError::new(
            "teams_rate_limited",
            "O Teams limitou as solicitações. Tente novamente em instantes.",
        )),
        _ => Err(AppError::new(
            "teams_request_failed",
            format!("Não foi possível {operation} (HTTP {status})."),
        )),
    }
}

pub fn network_block_payload_error(payload: &Value) -> Option<AppError> {
    let code = payload
        .pointer("/error/code")
        .or_else(|| payload.get("errorCode"))
        .and_then(Value::as_str)?;
    match code.to_ascii_lowercase().as_str() {
        "network_blocked" | "networkblock" | "access_blocked" => Some(AppError::new(
            "teams_network_blocked",
            "A política de rede do Teams bloqueou esta operação.",
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_transport_failure_allows_the_saved_session_to_remain_offline() {
        assert_eq!(map_session_error(token_endpoint_unavailable()).code, "microsoft_unavailable");
        assert_eq!(map_graph_session_error(token_endpoint_unavailable(), "Chat.Read").code, "microsoft_unavailable");
        assert_eq!(
            map_session_error(session::Error::LoginRequired("revoked".into())).code,
            "auth_required",
        );
    }

    #[test]
    fn callback_only_accepts_the_exact_microsoft_native_client_route() {
        assert!(is_microsoft_callback(
            &Url::parse(
                "https://login.microsoftonline.com/common/oauth2/nativeclient?code=x&state=y"
            )
            .unwrap()
        ));
        assert!(!is_microsoft_callback(
            &Url::parse("https://evil.example/common/oauth2/nativeclient?code=x").unwrap()
        ));
        assert!(!is_microsoft_callback(
            &Url::parse("https://login.microsoftonline.com/tenant/oauth2/nativeclient?code=x")
                .unwrap()
        ));
    }

    #[test]
    fn authorize_url_uses_teams_fixed_client_and_pkce_parameters() {
            let url = Url::parse(&authorize_url("challenge", "state", INITIAL_SCOPE)).unwrap();
        let pairs = url.query_pairs().into_owned().collect::<HashMap<_, _>>();
        assert_eq!(pairs.get("client_id").map(String::as_str), Some(CLIENT_ID));
        assert_eq!(
            pairs.get("redirect_uri").map(String::as_str),
            Some(REDIRECT_URI)
        );
        assert_eq!(pairs.get("response_type").map(String::as_str), Some("code"));
        assert_eq!(
            pairs.get("scope").map(String::as_str),
            Some("https://api.spaces.skype.com/.default offline_access")
        );
        assert_eq!(
            pairs.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(
            pairs.get("code_challenge").map(String::as_str),
            Some("challenge")
        );
        assert_eq!(pairs.get("state").map(String::as_str), Some("state"));
    }

    #[test]
    fn resource_refresh_matches_better_teams_default_grants() {
        assert_eq!(
            refresh_scope(&Scope::graph("User.Read")),
            "https://graph.microsoft.com/.default offline_access"
        );
        assert_eq!(
            refresh_scope(&Scope::graph("OnlineMeetings.ReadWrite")),
            "https://graph.microsoft.com/OnlineMeetings.ReadWrite offline_access"
        );
        assert_eq!(
            refresh_scope(&Scope::graph("Calendars.ReadBasic")),
            "https://graph.microsoft.com/Calendars.ReadWrite offline_access"
        );
        assert_eq!(
            refresh_scope(&Scope::new(CHAT_SERVICE_RESOURCE, CHAT_SERVICE_SCOPE)),
            "https://ic3.teams.office.com/.default offline_access"
        );
        assert_eq!(
            refresh_scope(&Scope::new("https://custom.example", "items.read")),
            "https://custom.example/items.read offline_access"
        );
    }

    #[test]
    fn teams_presence_uses_the_same_default_audience_grant_as_better_teams() {
        assert_eq!(
            refresh_scope(&Scope::new(
                "https://presence.teams.microsoft.com",
                "user_impersonation"
            )),
            "https://presence.teams.microsoft.com/.default offline_access"
        );
    }

    #[test]
    fn callback_requires_code_and_state_and_rejects_errors() {
        assert_eq!(
            parse_callback(
                "https://login.microsoftonline.com/common/oauth2/nativeclient?code=a%2Bb&state=s"
            )
            .unwrap(),
            ("a+b".into(), "s".into())
        );
        assert!(parse_callback("https://login.microsoftonline.com/common/oauth2/nativeclient?error=access_denied&state=s").is_err());
        assert!(
            parse_callback("https://login.microsoftonline.com/common/oauth2/nativeclient?code=x")
                .is_err()
        );
    }

    #[test]
    fn callback_code_is_returned_only_for_the_pending_state() {
        let callback = "https://login.microsoftonline.com/common/oauth2/nativeclient?code=one-time&state=correct";
        assert_eq!(
            validated_callback_code(callback, "correct").unwrap(),
            "one-time"
        );
        assert_eq!(
            validated_callback_code(callback, "different")
                .unwrap_err()
                .code,
            "auth_callback_state"
        );
    }
}
