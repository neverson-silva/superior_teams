#![cfg(target_os = "macos")]

use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_platform::{
    ImportedMetalPixelFormat, MacCameraCapture, MacMetalFrameImporter, request_camera_access,
};

#[test]
#[ignore = "requires macOS camera access and a Metal-capable camera pixel buffer"]
fn avfoundation_camera_frame_imports_into_native_metal_textures() {
    let permission = request_camera_access()
        .expect("AVFoundation permission request should start")
        .recv_timeout(std::time::Duration::from_secs(120))
        .expect("macOS should resolve the permission request");
    assert!(permission, "camera access was not authorized");

    let importer = MacMetalFrameImporter::new().expect("Metal texture cache should initialize");
    let mut capture = MacCameraCapture::start(0, 4).expect("authorized camera should start");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let imported = loop {
        if let Some(frame) = capture.try_next_frame() {
            let imported = importer
                .import_frame(&frame)
                .expect("Core Video camera frame should map to Metal textures");
            break (frame, imported);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "camera did not produce a frame before the deadline"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    };

    let (frame, metal_frame) = imported;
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
