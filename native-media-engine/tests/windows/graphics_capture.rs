#![cfg(target_os = "windows")]

use std::time::Duration;

use superiorteams_media_application::ScreenCaptureStartError;
use superiorteams_media_core::frame::{NativeResourceKind, PixelFormat};
use superiorteams_media_engine::MediaEngine;
use superiorteams_media_platform::{
    WindowsGraphicsCaptureConfig, WindowsGraphicsCaptureError, WindowsGraphicsCaptureFrameResource,
    WindowsGraphicsCaptureSession, WindowsGraphicsCaptureTarget,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};

#[test]
fn wgc_native_frame_resource_satisfies_cross_thread_core_contract() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<WindowsGraphicsCaptureFrameResource>();
}

#[test]
fn wgc_rejects_an_unbounded_frame_pool_configuration_before_initialization() {
    let config = WindowsGraphicsCaptureConfig {
        frame_pool_capacity: 1,
        ..WindowsGraphicsCaptureConfig::default()
    };
    let result = MediaEngine::for_host().screen_sharing().start_capture(
        "test-wgc-reject",
        (
            WindowsGraphicsCaptureTarget::Monitor(Default::default()),
            config,
        ),
    );

    assert!(matches!(
        result,
        Err(ScreenCaptureStartError::Adapter(
            WindowsGraphicsCaptureError::InvalidConfiguration(_)
        ))
    ));
}

#[test]
fn wgc_support_probe_reports_the_native_runtime_without_starting_capture() {
    let supported = WindowsGraphicsCaptureSession::is_supported()
        .expect("query native Windows Graphics Capture support");
    println!("Windows Graphics Capture supported: {supported}");
}

#[test]
#[ignore = "captures the visible monitor and requires an interactive session with explicit screen-capture consent"]
fn wgc_delivers_native_d3d11_frames_and_stops() {
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTONEAREST) };
    assert!(
        !monitor.0.is_null(),
        "Windows must provide an active monitor"
    );

    let mut capture = WindowsGraphicsCaptureSession::start(
        WindowsGraphicsCaptureTarget::Monitor(monitor),
        WindowsGraphicsCaptureConfig::default(),
    )
    .expect("start Windows Graphics Capture after user consent");
    let frame = capture
        .next_frame(Duration::from_secs(5))
        .expect("read a WGC frame")
        .expect("WGC frame should arrive within five seconds");
    assert_eq!(
        frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    assert_eq!(frame.metadata().format.pixel_format, PixelFormat::Bgra8);
    assert!(frame.metadata().format.width > 0);
    assert!(frame.metadata().format.height > 0);
    let resource = frame
        .native_resource()
        .expect("native D3D11 frame resource")
        .as_any()
        .downcast_ref::<WindowsGraphicsCaptureFrameResource>()
        .expect("Windows Graphics Capture resource");
    assert_eq!(resource.adapter_luid(), capture.adapter_luid());
    drop(frame);

    capture.stop().expect("stop Windows Graphics Capture");
    let metrics = capture.metrics();
    assert!(metrics.frame_notifications > 0);
    assert_eq!(metrics.frames_delivered, 1);
}
