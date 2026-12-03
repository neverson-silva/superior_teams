//! Windows-specific native media adapters.
//!
//! Media Foundation inventory is passive. Camera capture is a separate,
//! explicit API that retains samples through COM's Global Interface Table.

mod graphics_capture;
mod media_foundation;

pub use graphics_capture::{
    WindowsGraphicsCaptureConfig, WindowsGraphicsCaptureError, WindowsGraphicsCaptureFrameResource,
    WindowsGraphicsCaptureMetrics, WindowsGraphicsCapturePixelFormat,
    WindowsGraphicsCaptureSession, WindowsGraphicsCaptureTarget,
};
pub use media_foundation::{
    MediaFoundationCameraCapture, MediaFoundationCameraCaptureConfig,
    MediaFoundationCameraCaptureError, MediaFoundationCameraCaptureMetrics,
    MediaFoundationCameraFrame, MediaFoundationCodecConfig, MediaFoundationCodecDirection,
    MediaFoundationCodecError, MediaFoundationCodecFrame, MediaFoundationCodecMetrics,
    MediaFoundationCodecOutput, MediaFoundationCodecPolicy, MediaFoundationCodecSession,
    MediaFoundationCodecType, MediaFoundationD3d11Buffer, MediaFoundationD3dDeviceManager,
    MediaFoundationD3dPolicy, MediaFoundationEncodedPacket, MediaFoundationMftSelection,
    MediaFoundationVideoFormatRequest, collect_host_report,
};
