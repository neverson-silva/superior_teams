//! Pure domain types and rules for multi-account identity, capabilities, and OAuth profiles.

use serde::{Deserialize, Serialize};

pub const DEFAULT_PROFILE_ID: &str = "default";
pub const WORK_CLIENT_ID: &str = "1fec8e78-bce4-4aaf-ab1b-5451cc387264";
pub const PERSONAL_CLIENT_ID: &str = "8ec6bc83-69c8-4392-8f08-b3c986009232";
pub const MSA_TENANT_ID: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";
pub const OAUTH_REDIRECT_URI: &str = "https://login.microsoftonline.com/common/oauth2/nativeclient";
pub const WORK_INITIAL_SCOPE: &str = "https://api.spaces.skype.com/.default https://graph.microsoft.com/TeamworkCustomEmoji.Read offline_access";
pub const PERSONAL_INITIAL_SCOPE: &str = "https://api.spaces.skype.com/.default offline_access";
pub const COMMERCIAL_AUTHZ_URL: &str = "https://teams.cloud.microsoft/api/authsvc/v1.0/authz";
pub const CONSUMER_AUTHZ_URL: &str = "https://teams.live.com/api/auth/v1.0/authz/consumer";
pub const COMMERCIAL_ORIGIN: &str = "https://teams.cloud.microsoft";
pub const CONSUMER_ORIGIN: &str = "https://teams.live.com";
pub const CONSUMER_DEFAULT_CHAT_SERVICE: &str = "https://amer.ng.msg.teams.microsoft.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamsAuthMode {
    CommercialBearer,
    ConsumerSkypeToken,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountKind {
    #[default]
    WorkOrSchool,
    Personal,
}

impl AccountKind {
    pub const fn as_cli_value(self) -> &'static str {
        match self {
            Self::WorkOrSchool => "work",
            Self::Personal => "personal",
        }
    }

    pub fn parse_cli_value(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "work" | "school" | "workorschool" | "work_or_school" | "work-or-school"
            | "enterprise" | "org" => Some(Self::WorkOrSchool),
            "personal" | "consumer" | "consumers" | "msa" => Some(Self::Personal),
            _ => None,
        }
    }

    pub const fn capabilities(self) -> AccountCapabilities {
        AccountCapabilities::for_kind(self)
    }

    pub const fn auth_mode(self) -> TeamsAuthMode {
        match self {
            Self::WorkOrSchool => TeamsAuthMode::CommercialBearer,
            Self::Personal => TeamsAuthMode::ConsumerSkypeToken,
        }
    }
}

/// Pure feature capability matrix derived from [`AccountKind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountCapabilities {
    pub teams_and_channels: bool,
    pub organizations_switcher: bool,
    pub enterprise_presence: bool,
    pub organization_custom_emojis: bool,
    pub work_location: bool,
    pub exchange_absence: bool,
    pub directory_search: bool,
    pub chat_sections: bool,
    pub calendar: bool,
    pub calls_and_meetings: bool,
}

impl AccountCapabilities {
    pub const fn for_kind(kind: AccountKind) -> Self {
        match kind {
            AccountKind::WorkOrSchool => Self {
                teams_and_channels: true,
                organizations_switcher: true,
                enterprise_presence: true,
                organization_custom_emojis: true,
                work_location: true,
                exchange_absence: true,
                directory_search: true,
                chat_sections: true,
                calendar: true,
                calls_and_meetings: true,
            },
            AccountKind::Personal => Self {
                teams_and_channels: false,
                organizations_switcher: false,
                enterprise_presence: false,
                organization_custom_emojis: false,
                work_location: false,
                exchange_absence: false,
                directory_search: false,
                chat_sections: false,
                calendar: false,
                calls_and_meetings: true,
            },
        }
    }
}

/// Pure OAuth configuration derived from account kind and optional Entra tenant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountAuthConfig {
    pub kind: AccountKind,
    pub client_id: &'static str,
    pub authority: String,
    pub redirect_uri: &'static str,
    pub initial_scope: &'static str,
}

impl AccountAuthConfig {
    pub fn for_profile(kind: AccountKind, tenant_id: Option<&str>) -> Self {
        match kind {
            AccountKind::WorkOrSchool => Self {
                kind,
                client_id: WORK_CLIENT_ID,
                authority: normalize_tenant_id(tenant_id).unwrap_or_else(|| "common".to_owned()),
                redirect_uri: OAUTH_REDIRECT_URI,
                initial_scope: WORK_INITIAL_SCOPE,
            },
            AccountKind::Personal => Self {
                kind,
                client_id: PERSONAL_CLIENT_ID,
                authority: "consumers".to_owned(),
                redirect_uri: OAUTH_REDIRECT_URI,
                initial_scope: PERSONAL_INITIAL_SCOPE,
            },
        }
    }

    pub fn authorize_endpoint(&self) -> String {
        format!(
            "https://login.microsoftonline.com/{}/oauth2/v2.0/authorize",
            self.authority
        )
    }

    pub fn token_endpoint(&self) -> String {
        format!(
            "https://login.microsoftonline.com/{}/oauth2/v2.0/token",
            self.authority
        )
    }
}

/// Persisted metadata describing a local account profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountProfileRecord {
    pub profile_id: String,
    #[serde(default)]
    pub account_kind: AccountKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_tenant_id: Option<String>,
    #[serde(default)]
    pub last_used_at: i64,
    #[serde(default)]
    pub pending_login: bool,
}

impl AccountProfileRecord {
    pub fn new_default(account_kind: AccountKind, now_epoch_secs: i64) -> Self {
        Self {
            profile_id: DEFAULT_PROFILE_ID.to_owned(),
            account_kind,
            account_id: None,
            display_name: None,
            email: None,
            home_tenant_id: None,
            last_used_at: now_epoch_secs,
            pending_login: false,
        }
    }

    pub fn new_pending(profile_id: String, account_kind: AccountKind, now_epoch_secs: i64) -> Self {
        Self {
            profile_id,
            account_kind,
            account_id: None,
            display_name: None,
            email: None,
            home_tenant_id: None,
            last_used_at: now_epoch_secs,
            pending_login: true,
        }
    }

    pub fn is_authenticated_record(&self) -> bool {
        !self.pending_login
            && (self
                .account_id
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
                || self.email.as_deref().is_some_and(|v| !v.trim().is_empty())
                || self
                    .display_name
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty()))
    }

    pub fn primary_label(&self) -> Option<&str> {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .or_else(|| {
                self.email
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
            })
    }

    pub fn secondary_label(&self) -> Option<&str> {
        let email = self
            .email
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())?;
        if self.primary_label() == Some(email) {
            None
        } else {
            Some(email)
        }
    }

    pub fn matches_identity(&self, account_id: &str, kind: AccountKind) -> bool {
        if self.account_kind != kind {
            return false;
        }
        let target = account_id.trim();
        if target.is_empty() {
            return false;
        }
        self.account_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|existing| existing.eq_ignore_ascii_case(target))
    }
}

pub fn normalize_profile_id(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|value| !value.is_empty() && *value != DEFAULT_PROFILE_ID)
        .map(|value| {
            value
                .chars()
                .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
                .take(48)
                .collect::<String>()
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_PROFILE_ID.to_owned())
}

pub fn normalize_tenant_id(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| uuid::Uuid::parse_str(value).ok())
        .map(|value| value.to_string())
}

pub fn instance_key(profile_id: &str, tenant_id: Option<&str>) -> String {
    let profile = normalize_profile_id(Some(profile_id));
    match normalize_tenant_id(tenant_id) {
        Some(tenant) => format!("{profile}-tenant-{tenant}"),
        None => profile,
    }
}

pub fn format_instance_window_title(
    display_name: Option<&str>,
    email: Option<&str>,
    org_name: Option<&str>,
) -> String {
    let account = display_name
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or_else(|| email.map(str::trim).filter(|v| !v.is_empty()));
    let org = org_name.map(str::trim).filter(|v| !v.is_empty());
    match (account, org) {
        (Some(account), Some(org)) => format!("Superior Teams — {account} · {org}"),
        (Some(account), None) => format!("Superior Teams — {account}"),
        (None, Some(org)) => format!("Superior Teams — {org}"),
        (None, None) => "Superior Teams".to_owned(),
    }
}

pub fn find_duplicate_profile<'a>(
    profiles: &'a [AccountProfileRecord],
    current_profile_id: &str,
    account_id: &str,
    kind: AccountKind,
) -> Option<&'a AccountProfileRecord> {
    profiles.iter().find(|record| {
        record.profile_id != current_profile_id
            && !record.pending_login
            && record.matches_identity(account_id, kind)
    })
}

pub fn sort_profiles_for_display(profiles: &mut [AccountProfileRecord], active_profile_id: &str) {
    profiles.sort_by(|left, right| {
        let left_active = left.profile_id == active_profile_id;
        let right_active = right.profile_id == active_profile_id;
        right_active
            .cmp(&left_active)
            .then_with(|| right.last_used_at.cmp(&left.last_used_at))
            .then_with(|| left.profile_id.cmp(&right.profile_id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_config_matches_work_tenant_and_personal_endpoints() {
        let work = AccountAuthConfig::for_profile(AccountKind::WorkOrSchool, None);
        assert_eq!(work.client_id, WORK_CLIENT_ID);
        assert_eq!(
            work.authorize_endpoint(),
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize"
        );
        assert_eq!(
            work.token_endpoint(),
            "https://login.microsoftonline.com/common/oauth2/v2.0/token"
        );

        let tenant = "11111111-2222-3333-4444-555555555555";
        let work_tenant = AccountAuthConfig::for_profile(AccountKind::WorkOrSchool, Some(tenant));
        assert_eq!(
            work_tenant.authorize_endpoint(),
            format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize")
        );
        assert_eq!(
            work_tenant.token_endpoint(),
            format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token")
        );

        let personal = AccountAuthConfig::for_profile(AccountKind::Personal, Some(tenant));
        assert_eq!(personal.client_id, PERSONAL_CLIENT_ID);
        assert_eq!(personal.authority, "consumers");
        assert_eq!(personal.initial_scope, PERSONAL_INITIAL_SCOPE);
        assert_eq!(
            personal.authorize_endpoint(),
            "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize"
        );
    }

    #[test]
    fn duplicate_profile_detection_respects_account_kind_and_profile_id() {
        let records = vec![
            AccountProfileRecord {
                profile_id: "default".into(),
                account_kind: AccountKind::WorkOrSchool,
                account_id: Some("user-1".into()),
                display_name: Some("Alice".into()),
                email: Some("alice@contoso.com".into()),
                home_tenant_id: None,
                last_used_at: 10,
                pending_login: false,
            },
            AccountProfileRecord::new_pending("account-2".into(), AccountKind::WorkOrSchool, 20),
        ];

        assert!(
            find_duplicate_profile(&records, "account-2", "USER-1", AccountKind::WorkOrSchool)
                .is_some()
        );
        assert!(
            find_duplicate_profile(&records, "default", "user-1", AccountKind::WorkOrSchool)
                .is_none()
        );
        assert!(
            find_duplicate_profile(&records, "account-2", "user-1", AccountKind::Personal)
                .is_none()
        );
    }

    #[test]
    fn window_title_includes_account_and_optional_organization() {
        assert_eq!(
            format_instance_window_title(Some("Alice"), Some("alice@contoso.com"), None),
            "Superior Teams — Alice"
        );
        assert_eq!(
            format_instance_window_title(Some("Alice"), None, Some("Contoso")),
            "Superior Teams — Alice · Contoso"
        );
        assert_eq!(
            format_instance_window_title(None, Some("alice@contoso.com"), None),
            "Superior Teams — alice@contoso.com"
        );
        assert_eq!(
            format_instance_window_title(None, None, None),
            "Superior Teams"
        );
    }
}
