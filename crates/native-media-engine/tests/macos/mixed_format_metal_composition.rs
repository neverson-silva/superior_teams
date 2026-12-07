#![cfg(target_os = "macos")]

use std::ptr::{self, NonNull};

use objc2_core_foundation::{
    CFDictionary, CFMutableDictionary, CFRetained, CFString, CFType, kCFBooleanTrue,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_422YpCbCr8_yuvs,
    kCVReturnSuccess,
};
use superiorteams_media_engine::{MediaEngine, VideoCompositorPort};
use superiorteams_media_platform::{
    MacMetalCompositionRect, MacMetalCompositionTile, MacMetalFrameImporter, MacMetalYuvConversion,
    MacMetalYuvMatrix, MacMetalYuvRange, wrap_core_video_pixel_buffer,
};

#[test]
fn metal_composes_new_nv12_p010_and_yuyv_sources_in_one_headless_layout() {
    let importer = MacMetalFrameImporter::new().expect("Metal texture cache should initialize");
    let processor = MediaEngine::for_host()
        .video()
        .open_processor()
        .expect("Metal compute should initialize");
    let conversion = MacMetalYuvConversion {
        matrix: MacMetalYuvMatrix::Bt709,
        range: MacMetalYuvRange::Limited,
    };
    let frames = [
        wrap_core_video_pixel_buffer(
            synthetic_nv12_pixel_buffer(),
            "synthetic-mixed-nv12",
            "synthetic-composition-test",
            1,
            1,
        )
        .expect("Core Video should wrap an NV12 source"),
        wrap_core_video_pixel_buffer(
            synthetic_p010_pixel_buffer(),
            "synthetic-mixed-p010",
            "synthetic-composition-test",
            2,
            2,
        )
        .expect("Core Video should wrap a P010 source"),
        wrap_core_video_pixel_buffer(
            synthetic_yuyv_pixel_buffer(),
            "synthetic-mixed-yuyv",
            "synthetic-composition-test",
            3,
            3,
        )
        .expect("Core Video should wrap a YUYV source"),
    ];
    let expected_formats = [
        superiorteams_media_core::frame::PixelFormat::Nv12,
        superiorteams_media_core::frame::PixelFormat::P010,
        superiorteams_media_core::frame::PixelFormat::Yuyv,
    ];
    let tiles = frames
        .into_iter()
        .zip(expected_formats)
        .enumerate()
        .map(|(index, (frame, expected_format))| {
            assert_eq!(frame.metadata().format.pixel_format, expected_format);
            let imported = importer
                .import_frame(&frame)
                .expect("each native Core Video format should import to Metal");
            MacMetalCompositionTile {
                frame: imported,
                destination: MacMetalCompositionRect {
                    x: index as u32 * 2,
                    y: 0,
                    width: 2,
                    height: 2,
                },
                conversion,
            }
        })
        .collect();

    let (output, _) = processor
        .compose_video(6, 2, tiles)
        .expect("NV12, P010, and YUYV should share one composition pass")
        .wait_with_timing()
        .expect("Metal should complete the mixed-format composition");

    assert_eq!((output.width(), output.height()), (6, 2));
    assert_eq!(
        processor.composition_metrics(),
        superiorteams_media_platform::MacMetalCompositionMetrics {
            compositions_submitted: 1,
            tiles_submitted: 3,
            compute_dispatches_submitted: 4,
            gpu_blits_submitted: 0,
        }
    );
    assert_eq!(processor.metrics().frames_in_flight, 0);
}

fn synthetic_nv12_pixel_buffer() -> CFRetained<CVPixelBuffer> {
    let pixel_buffer = create_pixel_buffer(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
    let _locked = lock_pixel_buffer(&pixel_buffer, "lock synthetic NV12 planes");
    let luma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 0).cast::<u8>();
    let chroma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 1).cast::<u8>();
    assert!(
        !luma.is_null(),
        "NV12 luma plane should have a base address"
    );
    assert!(
        !chroma.is_null(),
        "NV12 chroma plane should have a base address"
    );
    let luma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 0);
    let chroma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 1);
    for row in 0..2 {
        unsafe { luma.add(row * luma_stride).write_bytes(16, 2) };
    }
    unsafe { chroma.write_bytes(128, chroma_stride.min(2)) };
    drop(_locked);
    pixel_buffer
}

fn synthetic_p010_pixel_buffer() -> CFRetained<CVPixelBuffer> {
    let pixel_buffer = create_pixel_buffer(kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange);
    let _locked = lock_pixel_buffer(&pixel_buffer, "lock synthetic P010 planes");
    let luma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 0).cast::<u16>();
    let chroma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 1).cast::<u16>();
    assert!(
        !luma.is_null(),
        "P010 luma plane should have a base address"
    );
    assert!(
        !chroma.is_null(),
        "P010 chroma plane should have a base address"
    );
    let luma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 0) / 2;
    for row in 0..2 {
        let row_ptr = unsafe { luma.add(row * luma_stride) };
        unsafe {
            row_ptr.write_unaligned(64 << 6);
            row_ptr.add(1).write_unaligned(64 << 6);
        }
    }
    unsafe {
        chroma.write_unaligned(512 << 6);
        chroma.add(1).write_unaligned(512 << 6);
    }
    drop(_locked);
    pixel_buffer
}

fn synthetic_yuyv_pixel_buffer() -> CFRetained<CVPixelBuffer> {
    let pixel_buffer = create_pixel_buffer(kCVPixelFormatType_422YpCbCr8_yuvs);
    let _locked = lock_pixel_buffer(&pixel_buffer, "lock synthetic YUYV buffer");
    let base = CVPixelBufferGetBaseAddress(&pixel_buffer).cast::<u8>();
    assert!(!base.is_null(), "YUYV buffer should have a base address");
    let row_stride = CVPixelBufferGetBytesPerRow(&pixel_buffer);
    for row in 0..2 {
        let row_ptr = unsafe { base.add(row * row_stride) };
        unsafe {
            row_ptr.write(16);
            row_ptr.add(1).write(128);
            row_ptr.add(2).write(16);
            row_ptr.add(3).write(128);
        }
    }
    drop(_locked);
    pixel_buffer
}

fn create_pixel_buffer(pixel_format: u32) -> CFRetained<CVPixelBuffer> {
    let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
    let attributes = CFMutableDictionary::<CFString, CFType>::empty();
    unsafe {
        attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &*iosurface_properties);
        attributes.set(
            kCVPixelBufferMetalCompatibilityKey,
            kCFBooleanTrue.expect("Core Foundation should expose its true singleton"),
        );
    }

    let mut pixel_buffer_ptr = ptr::null_mut();
    let status = unsafe {
        CVPixelBufferCreate(
            None,
            2,
            2,
            pixel_format,
            Some(attributes.as_opaque()),
            NonNull::from(&mut pixel_buffer_ptr),
        )
    };
    assert_eq!(
        status, kCVReturnSuccess,
        "Core Video pixel-buffer allocation"
    );
    unsafe {
        CFRetained::from_raw(NonNull::new(pixel_buffer_ptr).expect("Core Video returned a buffer"))
    }
}

fn lock_pixel_buffer<'a>(pixel_buffer: &'a CVPixelBuffer, label: &str) -> LockedPixelBuffer<'a> {
    let status = unsafe { CVPixelBufferLockBaseAddress(pixel_buffer, CVPixelBufferLockFlags(0)) };
    assert_eq!(status, kCVReturnSuccess, "{label}");
    LockedPixelBuffer(pixel_buffer)
}

struct LockedPixelBuffer<'a>(&'a CVPixelBuffer);

impl Drop for LockedPixelBuffer<'_> {
    fn drop(&mut self) {
        let status = unsafe { CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags(0)) };
        assert_eq!(status, kCVReturnSuccess, "unlock synthetic pixel buffer");
    }
}
