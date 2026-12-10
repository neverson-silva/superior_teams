use std::fmt;

use serde::Deserialize;
use session::{IC3, Request, Scope, Session};

use crate::error::{Error, Result};

pub const TOKENS_URL: &str = "https://teams.microsoft.com/trap/tokens";
pub const DEFAULT_RELAY_HOST: &str = "gateway-eu.az.relay.teams.cloud.microsoft";

pub fn ic3_scope() -> Scope {
    Scope::new(IC3, "Teams.AccessAsUser.All")
}

#[derive(Clone, Deserialize)]
pub struct RelayCredentials {
    #[serde(default)]
    pub realm: String,
    pub username: String,
    pub password: String,
}

impl fmt::Debug for RelayCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RelayCredentials")
            .field("realm", &self.realm)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct TokensAnswer {
    tokens: Vec<RelayCredentials>,
    #[serde(default)]
    expires: u64,
}

#[derive(Debug, Clone)]
pub struct RelayGrant {
    pub credentials: RelayCredentials,
    pub expires_in_seconds: u64,
}

pub async fn fetch_relay_grant(session: &Session) -> Result<RelayGrant> {
    let mut request = Request::get(TOKENS_URL);
    request.headers = vec![
        ("api-version".into(), "2".into()),
        ("X-MS-Migration".into(), "True".into()),
        ("Accept".into(), "application/json, text/javascript".into()),
    ];
    let response = session.send(request, &ic3_scope()).await?;
    let answer: TokensAnswer = serde_json::from_value(response.body)
        .map_err(|error| Error::Signaling(format!("trap/tokens answer: {error}")))?;
    let credentials = answer
        .tokens
        .into_iter()
        .next()
        .ok_or_else(|| Error::Signaling("trap/tokens returned no relay token".into()))?;
    Ok(RelayGrant {
        credentials,
        expires_in_seconds: answer.expires,
    })
}
