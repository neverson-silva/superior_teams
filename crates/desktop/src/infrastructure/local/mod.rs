pub(crate) mod account_registry;
pub(crate) mod attachment_documents;
pub(crate) mod attachment_file;
pub(crate) mod attachment_media_preview;
pub(crate) mod avatar_cache;
pub(crate) mod camera_capture_hub;
#[path = "database_adapter.rs"]
pub mod database;
pub(crate) mod desktop_notifications;
#[cfg(target_os = "linux")]
mod gpu_adapter_selection;
pub(crate) mod instance_ipc;
pub(crate) mod media_devices;
pub(crate) mod meeting_backgrounds;
mod rocks_database;

#[cfg(target_os = "linux")]
pub(crate) use gpu_adapter_selection::configure_gpui_gpu_preference;
#[cfg(not(target_os = "linux"))]
pub(crate) fn configure_gpui_gpu_preference() {}

use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use crate::domain::account::{
    AccountKind, DEFAULT_PROFILE_ID, normalize_profile_id, normalize_tenant_id,
};

static INSTANCE_PROFILE: OnceLock<String> = OnceLock::new();
static INSTANCE_TENANT: OnceLock<Option<String>> = OnceLock::new();
static INSTANCE_ACCOUNT_KIND: OnceLock<RwLock<AccountKind>> = OnceLock::new();

pub(crate) fn initialize_instance_profile(value: Option<&str>) {
    let value = normalize_profile_id(value);
    let _ = INSTANCE_PROFILE.set(value);
}

pub(crate) fn instance_profile() -> &'static str {
    INSTANCE_PROFILE
        .get()
        .map(String::as_str)
        .unwrap_or(DEFAULT_PROFILE_ID)
}

pub(crate) fn initialize_instance_tenant(value: Option<&str>) {
    let tenant = normalize_tenant_id(value);
    let _ = INSTANCE_TENANT.set(tenant);
}

pub(crate) fn instance_tenant() -> Option<&'static str> {
    INSTANCE_TENANT.get().and_then(Option::as_deref)
}

pub(crate) fn initialize_instance_account_kind(value: Option<&str>) {
    let kind = value
        .and_then(AccountKind::parse_cli_value)
        .unwrap_or(AccountKind::WorkOrSchool);
    let slot = INSTANCE_ACCOUNT_KIND.get_or_init(|| RwLock::new(kind));
    if let Ok(mut guard) = slot.write() {
        *guard = kind;
    }
}

pub(crate) fn set_instance_account_kind(kind: AccountKind) {
    let slot = INSTANCE_ACCOUNT_KIND.get_or_init(|| RwLock::new(kind));
    if let Ok(mut guard) = slot.write() {
        *guard = kind;
    }
}

pub(crate) fn instance_account_kind() -> AccountKind {
    INSTANCE_ACCOUNT_KIND
        .get()
        .and_then(|slot| slot.read().ok().map(|guard| *guard))
        .unwrap_or(AccountKind::WorkOrSchool)
}

pub(crate) fn shared_config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("com", "SuperiorTeams", "Superior Teams")
        .map(|directories| directories.config_dir().to_path_buf())
}

pub(crate) fn app_dirs_for(
    profile: &str,
    tenant: Option<&str>,
) -> Option<directories::ProjectDirs> {
    // Keep GPUI's local persistence and media cache separate from Qt's store.
    let profile = normalize_profile_id(Some(profile));
    let app_name = if profile == DEFAULT_PROFILE_ID {
        "app.gpui-dev".to_owned()
    } else {
        format!("app.gpui-dev-{profile}")
    };
    let app_name = normalize_tenant_id(tenant)
        .map(|tenant| format!("{app_name}-tenant-{tenant}"))
        .unwrap_or(app_name);
    directories::ProjectDirs::from("com", "superiorteams", &app_name)
}

pub(crate) fn preferences_dir_for(profile: &str, tenant: Option<&str>) -> Option<PathBuf> {
    let profile = normalize_profile_id(Some(profile));
    let app_name = if profile == DEFAULT_PROFILE_ID {
        "Superior Teams".to_owned()
    } else {
        format!("Superior Teams {profile}")
    };
    let app_name = normalize_tenant_id(tenant)
        .map(|tenant| format!("{app_name} tenant {tenant}"))
        .unwrap_or(app_name);
    directories::ProjectDirs::from("com", "SuperiorTeams", &app_name)
        .map(|directories| directories.config_dir().to_path_buf())
}

pub(crate) fn app_dirs() -> Option<directories::ProjectDirs> {
    app_dirs_for(instance_profile(), instance_tenant())
}

pub(crate) mod incoming_call_ringtone;
pub(crate) mod sound_cues;
