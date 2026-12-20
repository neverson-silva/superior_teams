//! Platform-specific hardware detection and acceleration adapters.

pub mod detection;
pub mod linux;
#[cfg(target_os = "linux")]
pub mod linux_resolver;
pub mod macos;
pub mod windows;
