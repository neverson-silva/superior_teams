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
pub(crate) mod media_devices;
pub(crate) mod meeting_backgrounds;
mod rocks_database;

#[cfg(target_os = "linux")]
pub(crate) use gpu_adapter_selection::configure_gpui_gpu_preference;
#[cfg(not(target_os = "linux"))]
pub(crate) fn configure_gpui_gpu_preference() {}

use std::sync::OnceLock;

static INSTANCE_PROFILE: OnceLock<String> = OnceLock::new();
static INSTANCE_TENANT: OnceLock<Option<String>> = OnceLock::new();

pub(crate) fn initialize_instance_profile(value: Option<&str>) {
    let value = value
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "default")
        .map(|value| {
            value
                .chars()
                .filter(|character| character.is_ascii_alphanumeric() || *character == '-')
                .take(48)
                .collect::<String>()
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "default".to_owned());
    let _ = INSTANCE_PROFILE.set(value);
}

pub(crate) fn instance_profile() -> &'static str {
    INSTANCE_PROFILE
        .get()
        .map(String::as_str)
        .unwrap_or("default")
}

pub(crate) fn initialize_instance_tenant(value: Option<&str>) {
    let tenant = value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| uuid::Uuid::parse_str(value).ok())
        .map(|value| value.to_string());
    let _ = INSTANCE_TENANT.set(tenant);
}

pub(crate) fn instance_tenant() -> Option<&'static str> {
    INSTANCE_TENANT.get().and_then(Option::as_deref)
}

pub(crate) fn app_dirs() -> Option<directories::ProjectDirs> {
    // Keep GPUI's local persistence and media cache separate from Qt's store.
    let profile = instance_profile();
    let app_name = if profile == "default" {
        "app.gpui-dev".to_owned()
    } else {
        format!("app.gpui-dev-{profile}")
    };
    let app_name = instance_tenant()
        .map(|tenant| format!("{app_name}-tenant-{tenant}"))
        .unwrap_or(app_name);
    directories::ProjectDirs::from("com", "superiorteams", &app_name)
}

pub(crate) mod incoming_call_ringtone;
pub(crate) mod sound_cues;
