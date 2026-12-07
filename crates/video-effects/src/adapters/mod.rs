//! Platform adapters. Platform-only implementations belong in their own
//! submodules and must not leak native types into the shared application core.

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "windows")]
pub mod windows;
