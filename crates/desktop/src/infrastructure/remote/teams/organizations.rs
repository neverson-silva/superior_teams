use super::*;
use crate::startup_trace::TraceHttpRequest as _;

impl StartupData {
    /// Lists the home tenant and guest organizations associated with this
    /// Microsoft account, using the same Teams identity endpoint as its org
    /// switcher.
    pub async fn list_organizations(
        &self,
    ) -> Result<Vec<crate::domain::teams::Organization>, AppError> {
        let region = self
            .authz_cache
            .get(&self.auth)
            .await
            .map_err(|_| {
                AppError::new(
                    "teams_organizations_region",
                    "Não foi possível identificar a região da conta Teams.",
                )
            })?
            .mt_region;
        if region.is_empty()
            || region.len() > 24
            || !region
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(AppError::new(
                "teams_organizations_region",
                "A região da conta Teams retornou um formato inválido.",
            ));
        }
        let url = format!("https://teams.cloud.microsoft/api/mt/{region}/beta/users/tenants");
        let token = self
            .auth
            .access_token(TEAMS_SPACES_RESOURCE, TEAMS_SPACES_SCOPE)
            .await
            .map_err(auth_app_error)?;
        let mut response = self
            .http
            .get(&url)
            .bearer_auth(&token)
            .header("Accept", "application/json")
            .send_traced()
            .await
            .map_err(|_| {
                AppError::new(
                    "teams_organizations_unavailable",
                    "Não foi possível carregar as organizações da conta.",
                )
            })?;
        if response.status() == reqwest::StatusCode::NOT_FOUND
            && !region.eq_ignore_ascii_case("emea")
        {
            let fallback_url = "https://teams.cloud.microsoft/api/mt/emea/beta/users/tenants";
            response = self
                .http
                .get(fallback_url)
                .bearer_auth(&token)
                .header("Accept", "application/json")
                .send_traced()
                .await
                .map_err(|_| {
                    AppError::new(
                        "teams_organizations_unavailable",
                        "Não foi possível carregar as organizações da conta.",
                    )
                })?;
        }
        if !response.status().is_success() {
            return Err(AppError::new(
                if response.status().as_u16() == 403 {
                    "teams_organizations_forbidden"
                } else {
                    "teams_organizations_unavailable"
                },
                format!(
                    "O Teams respondeu HTTP {} ao carregar as organizações (region={region}).",
                    response.status().as_u16()
                ),
            ));
        }
        let rows = response.json::<Value>().await.map_err(|_| {
            AppError::new(
                "teams_organizations_invalid",
                "A resposta de organizações do Teams não pôde ser lida.",
            )
        })?;
        let mut organizations = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let id = row.get("tenantId")?.as_str()?.trim().to_ascii_lowercase();
                let name = row.get("tenantName")?.as_str()?.trim().to_owned();
                if uuid::Uuid::parse_str(&id).is_err() || name.is_empty() {
                    return None;
                }
                Some(crate::domain::teams::Organization {
                    id,
                    name,
                    guest: row
                        .get("userType")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind.eq_ignore_ascii_case("guest")),
                    user_id: row
                        .get("userId")
                        .and_then(Value::as_str)
                        .map(str::to_ascii_lowercase),
                })
            })
            .collect::<Vec<_>>();
        organizations.sort_by_key(|organization| organization.guest);
        if organizations.is_empty() {
            return Err(AppError::new(
                "teams_organizations_invalid",
                "O Teams não retornou uma organização válida para esta conta.",
            ));
        }
        Ok(organizations)
    }
}
