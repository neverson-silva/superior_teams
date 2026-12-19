pub mod assets;
pub mod i18n;
pub mod theme;

pub mod activity;
pub mod auth;
pub mod calendar;
pub mod chat;
pub mod meeting;
pub(crate) mod native_tray;
pub mod navigation;
#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    all(target_os = "macos", feature = "dev-profiling")
))]
pub(crate) mod notifications;
pub mod search;
pub mod settings;
pub mod shared;
pub mod teams;
pub mod windowing;

pub mod app;
