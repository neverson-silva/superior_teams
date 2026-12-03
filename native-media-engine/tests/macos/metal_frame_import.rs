#![cfg(target_os = "macos")]

use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_platform::{
    ImportedMetalPixelFormat, MacCameraCapture, MacCameraCaptureError, MacCoreVideoPixelBuffer,
    MacMetalFrameImporter, request_camera_access,
};
#[path = "support.rs"]
mod support;

#[test]
#[ignore = "requires macOS camera access and a Metal-capable camera pixel buffer"]
fn avfoundation_camera_frame_imports_into_native_metal_textures() {
    let permission = request_camera_access()
        .expect("AVFoundation permission request should start")
        .recv_timeout(std::time::Duration::from_secs(120))
        .expect("macOS should resolve the permission request");
    assert!(permission, "camera access was not authorized");

    let importer = MacMetalFrameImporter::new().expect("Metal texture cache should initialize");
    let (mut capture, frame) = support::retry_device_until_signal(
        "AVFoundation camera frame",
        support::SignalRetryPolicy::for_device(std::time::Duration::from_secs(1)),
        || MacCameraCapture::start(0, 4),
        |capture, timeout| {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        },
        MacCameraCapture::stop,
        |error| {
            !matches!(
                error,
                MacCameraCaptureError::Queue(_)
                    | MacCameraCaptureError::CameraPermission(_)
                    | MacCameraCaptureError::EmptyDeviceId
            )
        },
    )
    .expect("grant camera permission and connect a camera; startup and first-frame acquisition retry for five seconds");
    let storage = frame
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("AVFoundation frame should retain Core Video storage");
    assert!(storage.is_iosurface_backed());
    let imported = importer
        .import_frame(&frame)
        .expect("Core Video camera frame should map to Metal textures");

    let metal_frame = imported;
    let format = &frame.metadata().format;
    let width = format.width as usize;
    let height = format.height as usize;
    let planes = metal_frame.planes();
    match format.pixel_format {
        PixelFormat::Nv12 => {
            assert_eq!(planes.len(), 2);
            assert_eq!(
                (
                    planes[0].pixel_format(),
                    planes[0].width(),
                    planes[0].height()
                ),
                (ImportedMetalPixelFormat::R8Unorm, width, height)
            );
            assert_eq!(
                (
                    planes[1].pixel_format(),
                    planes[1].width(),
                    planes[1].height()
                ),
                (ImportedMetalPixelFormat::Rg8Unorm, width / 2, height / 2)
            );
        }
        PixelFormat::P010 => {
            assert_eq!(planes.len(), 2);
            assert_eq!(planes[0].pixel_format(), ImportedMetalPixelFormat::R16Unorm);
            assert_eq!(
                planes[1].pixel_format(),
                ImportedMetalPixelFormat::Rg16Unorm
            );
        }
        PixelFormat::Bgra8 => {
            assert_eq!(planes.len(), 1);
            assert_eq!(
                planes[0].pixel_format(),
                ImportedMetalPixelFormat::Bgra8Unorm
            );
            assert_eq!((planes[0].width(), planes[0].height()), (width, height));
        }
        other => panic!("unexpected camera pixel format: {other:?}"),
    }

    capture
        .stop()
        .expect("capture should stop while imported texture is retained");
}
