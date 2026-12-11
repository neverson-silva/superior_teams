pub(crate) mod avatar_cache;
pub mod database;
pub(crate) mod media_devices;
pub(crate) mod meeting_backgrounds;
pub(crate) mod message_media;
pub(crate) mod turso_adapter;

pub(crate) fn app_dirs() -> Option<directories::ProjectDirs> {
    // Keep GPUI's embedded Turso database and media cache separate from Qt's:
    // Turso holds an exclusive file lock while the owning process is running.
    directories::ProjectDirs::from("com", "superiorteams", "app.gpui-dev")
}
