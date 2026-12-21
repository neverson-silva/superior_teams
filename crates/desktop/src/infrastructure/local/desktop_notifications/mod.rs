#[cfg(target_os = "linux")]
pub(crate) const DESKTOP_APP_ID: &str = "com.superiorteams.SuperiorTeams";

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod native;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod xwayland;
#[cfg(target_os = "linux")]
mod xwayland_helper;

#[cfg(target_os = "linux")]
pub(crate) use linux::DesktopNotifications;
#[cfg(target_os = "macos")]
pub(crate) use macos::DesktopNotifications;
#[cfg(target_os = "windows")]
pub(crate) use windows::DesktopNotifications;

#[cfg(target_os = "linux")]
pub(crate) fn run_xwayland_notification_helper() {
    xwayland_helper::run();
}
