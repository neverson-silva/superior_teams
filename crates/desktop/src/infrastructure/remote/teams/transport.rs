//! Hexagonal Teams HTTP/realtime transport adapter decoupling commercial
//! (Entra ID / IC3 Bearer) and consumer (MSA / Skype token) protocols.

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};
use serde_json::Value;

use crate::auth::{AuthError, AuthService};
use crate::domain::account::{
    AccountKind, COMMERCIAL_ORIGIN, CONSUMER_DEFAULT_CHAT_SERVICE, CONSUMER_ORIGIN, TeamsAuthMode,
};
use crate::domain::user::CurrentUserProfile;
use crate::infrastructure::remote::teams::AuthzRegionCache;

/// Resolved transport authentication credential for ChatSvc and Trouter registrar.
#[derive(Clone, Debug)]
pub(crate) enum TeamsTransportCredential {
    CommercialBearer(String),
    ConsumerSkypeToken(String),
}

impl TeamsTransportCredential {
    pub(crate) fn apply_to_chat_request(
        &self,
        request: reqwest::RequestBuilder,
    ) -> reqwest::RequestBuilder {
        match self {
            Self::CommercialBearer(token) => request.bearer_auth(token),
            Self::ConsumerSkypeToken(token) => {
                request.header("Authentication", format!("skypetoken={token}"))
            }
        }
    }

    pub(crate) fn apply_to_registrar_request(
        &self,
        request: reqwest::RequestBuilder,
    ) -> reqwest::RequestBuilder {
        match self {
            Self::CommercialBearer(token) => request.bearer_auth(token),
            Self::ConsumerSkypeToken(token) => request.header("X-Skypetoken", token),
        }
    }
}

pub(crate) fn transport_origin(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::WorkOrSchool => COMMERCIAL_ORIGIN,
        AccountKind::Personal => CONSUMER_ORIGIN,
    }
}

/// Resolves the active conversations collection URL for ChatSvc.
///
/// Commercial accounts retain the canonical Teams cloud ChatSvc route; consumer
/// accounts resolve `regionGtms.chatService` from `authz/consumer`, falling back
/// to the consumer default host.
pub(crate) async fn resolve_chat_service_root(
    auth: &AuthService,
    authz_cache: &AuthzRegionCache,
    commercial_default: &str,
) -> String {
    if auth.account_kind() == AccountKind::WorkOrSchool {
        return commercial_default.to_owned();
    }
    let base = authz_cache
        .get(auth)
        .await
        .ok()
        .and_then(|snap| snap.chat_service_url)
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| CONSUMER_DEFAULT_CHAT_SERVICE.to_owned());
    conversations_root_from_base(&base)
}

pub(crate) fn conversations_root_from_base(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.ends_with("/v1/users/ME/conversations") {
        trimmed.to_owned()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/users/ME/conversations")
    } else {
        format!("{trimmed}/v1/users/ME/conversations")
    }
}

/// Acquires the appropriate ChatSvc / Trouter transport credential for the
/// current account kind.
pub(crate) async fn acquire_transport_credential(
    auth: &AuthService,
    authz_cache: &AuthzRegionCache,
    ic3_resource: &str,
    ic3_scope: &str,
    force_refresh: bool,
    claims: Option<&str>,
) -> Result<TeamsTransportCredential, AuthError> {
    match auth.account_kind().auth_mode() {
        TeamsAuthMode::CommercialBearer => {
            let token = if force_refresh || claims.is_some() {
                auth.refresh_access_token_with_claims(ic3_resource, ic3_scope, claims)
                    .await?
            } else {
                auth.access_token(ic3_resource, ic3_scope).await?
            };
            Ok(TeamsTransportCredential::CommercialBearer(token))
        }
        TeamsAuthMode::ConsumerSkypeToken => {
            let snapshot = if force_refresh {
                authz_cache.force_refresh(auth).await
            } else {
                authz_cache.get(auth).await
            }
            .map_err(|detail| AuthError {
                code: if detail.starts_with("access_token:auth_required")
                    || detail.contains("authz_http:401")
                {
                    "auth_required"
                } else {
                    "auth_token_endpoint_unavailable"
                },
                message: format!("Não foi possível autenticar a sessão Teams pessoal ({detail})."),
            })?;
            if snapshot.skype_token.trim().is_empty() {
                return Err(AuthError {
                    code: "auth_access_token_missing",
                    message: "A Microsoft não retornou o token Skype da conta pessoal.".into(),
                });
            }
            Ok(TeamsTransportCredential::ConsumerSkypeToken(
                snapshot.skype_token,
            ))
        }
    }
}

/// Resilient consumer identity fallback: decodes the `skypeid` claim from a
/// verified `skypeToken` JWT when Microsoft Graph `/me` is unavailable for a
/// personal Microsoft account.
pub(crate) fn consumer_profile_from_skype_token(skype_token: &str) -> Option<CurrentUserProfile> {
    let payload_segment = skype_token.split('.').nth(1)?;
    let decoded = [&URL_SAFE_NO_PAD, &URL_SAFE, &STANDARD_NO_PAD, &STANDARD]
        .iter()
        .find_map(|engine| engine.decode(payload_segment).ok())?;
    let claims: Value = serde_json::from_slice(&decoded).ok()?;
    let skype_id = claims
        .get("skypeid")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let id = if skype_id.starts_with("8:") {
        skype_id.to_owned()
    } else if skype_id.starts_with("live:") {
        format!("8:{skype_id}")
    } else {
        format!("8:live:{skype_id}")
    };
    let display_name = claims
        .get("name")
        .or_else(|| claims.get("displayName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let email = claims
        .get("email")
        .or_else(|| claims.get("upn"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Some(CurrentUserProfile {
        id,
        display_name,
        mail: email.clone(),
        user_principal_name: email,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_consumer_conversations_root_from_region_gtms() {
        assert_eq!(
            conversations_root_from_base("https://amer.ng.msg.teams.microsoft.com/"),
            "https://amer.ng.msg.teams.microsoft.com/v1/users/ME/conversations"
        );
        assert_eq!(
            conversations_root_from_base("https://msgapi.teams.live.com/v1"),
            "https://msgapi.teams.live.com/v1/users/ME/conversations"
        );
        assert_eq!(
            conversations_root_from_base(
                "https://teams.cloud.microsoft/api/chatsvc/amer/v1/users/ME/conversations"
            ),
            "https://teams.cloud.microsoft/api/chatsvc/amer/v1/users/ME/conversations"
        );
    }

    #[test]
    fn extracts_consumer_identity_from_skype_token_jwt() {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256"}"#);
        let payload = URL_SAFE_NO_PAD.encode(
            br#"{"skypeid":"live:.cid.1234abcd","name":"Alex Personal","email":"alex@outlook.com"}"#,
        );
        let token = format!("{header}.{payload}.sig");
        let profile = consumer_profile_from_skype_token(&token).expect("valid consumer JWT");
        assert_eq!(profile.id, "8:live:.cid.1234abcd");
        assert_eq!(profile.display_name.as_deref(), Some("Alex Personal"));
        assert_eq!(profile.mail.as_deref(), Some("alex@outlook.com"));
    }
}
