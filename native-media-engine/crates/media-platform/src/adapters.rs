//! Outbound-port implementations backed by the current native platform.

use superiorteams_media_application::ports::foundation::CapabilityDiscoveryPort;
use superiorteams_media_core::capability::CapabilityReport;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Zero-sized adapter set constructed by the `media-engine` composition root.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativePlatformAdapters;

impl CapabilityDiscoveryPort for NativePlatformAdapters {
    fn collect_host_report(&self) -> CapabilityReport {
        super::collect_host_report()
    }
}

#[cfg(target_os = "linux")]
pub use linux::{LinuxCameraCaptureRequest, LinuxPipeWireAudioCaptureRequest};
#[cfg(target_os = "macos")]
pub use macos::{
    MacCameraCaptureRequest, MacMetalCoreVideoOutputRequest, MacScreenCaptureRequest,
    MacVideoDecoderRequest, MacVideoEncoderInputRoute, MacVideoEncoderRequest,
};
