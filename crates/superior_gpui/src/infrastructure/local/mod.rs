pub mod database;
pub(crate) mod media_devices;
pub(crate) mod message_media;
pub(crate) mod turso_adapter;

pub(crate) fn app_dirs() -> Option<directories::ProjectDirs> {
    // Match Qt's account-scoped database and media cache. Startup resolves the
    // signed-in profile first, then opens only that account's hashed database.
    directories::ProjectDirs::from("com", "superiorteams", "app")
}
