#![cfg(target_os = "macos")]

use std::ptr::{self, NonNull};

use objc2_core_foundation::{
    CFDictionary, CFMutableDictionary, CFRetained, CFString, CFType, kCFBooleanTrue,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVReturnSuccess,
};
use superiorteams_media_core::{
    codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
    frame::{ColorRange, NativeResourceKind, PixelFormat},
};
use superiorteams_media_platform::{
    ImportedMetalPixelFormat, MacCoreVideoPixelBuffer, MacMetalFrameImporter,
    MacMetalVideoProcessor, MacMetalYuvConversion, MacMetalYuvMatrix, MacMetalYuvRange,
    MacVideoEncoderError, MacVideoEncoderInputRoute, MacVideoEncoderRequest,
    wrap_core_video_pixel_buffer,
};

#[test]
fn core_video_p010_iosurface_imports_and_runs_metal_compute_in_both_ranges() {
    let importer = MacMetalFrameImporter::new().expect("a Metal device should be available");
    let processor = MacMetalVideoProcessor::new().expect("a Metal device should be available");

    for (pixel_format, code_range, expected_range, white_code) in [
        (
            kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
            MacMetalYuvRange::Limited,
            ColorRange::Limited,
            940,
        ),
        (
            kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
            MacMetalYuvRange::Full,
            ColorRange::Full,
            1023,
        ),
    ] {
        let pixel_buffer = synthetic_p010_pixel_buffer(pixel_format, white_code);
        let frame = wrap_core_video_pixel_buffer(
            pixel_buffer,
            "synthetic-p010-iosurface",
            "metal-test-device",
            1,
            33_333_333,
        )
        .expect("Core Video should describe the synthetic P010 pixel buffer");
        let storage = frame
            .native_resource()
            .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
            .expect("P010 should retain its native Core Video storage");
        assert!(storage.is_iosurface_backed());

        assert_eq!(
            frame.native_resource_kind(),
            Some(NativeResourceKind::GpuSurface)
        );
        assert_eq!(frame.metadata().timestamp_ns, 33_333_333);
        assert_eq!(frame.metadata().format.pixel_format, PixelFormat::P010);
        assert_eq!(frame.metadata().format.bit_depth, 10);
        assert_eq!(frame.metadata().format.colorimetry.range, expected_range);
        assert_eq!(frame.metadata().format.planes.len(), 2);

        let encoder_request = |codec, profile| MacVideoEncoderRequest {
            config: VideoEncoderConfig::new(
                codec,
                profile,
                2,
                2,
                30,
                1,
                500_000,
                60,
                HardwareAccelerationPolicy::RequireHardware,
            )
            .unwrap(),
            packet_queue_capacity: 2,
            max_packet_bytes: 1024 * 1024,
        };
        let mut h264 = encoder_request(VideoCodec::H264, VideoCodecProfile::H264Main);
        h264.config.input_pixel_format = Some(PixelFormat::Bgra8);
        assert!(matches!(
            h264.negotiate_native_input(&frame),
            Err(MacVideoEncoderError::InputPixelFormatUnsupported(
                PixelFormat::P010
            ))
        ));
        let (hevc, route) = encoder_request(VideoCodec::Hevc, VideoCodecProfile::HevcMain10)
            .negotiate_native_input(&frame)
            .unwrap();
        assert_eq!(route, MacVideoEncoderInputRoute::Direct);
        assert_eq!(
            hevc.config.input_pixel_format,
            (expected_range == ColorRange::Limited).then_some(PixelFormat::P010)
        );

        let imported = importer
            .import_frame(&frame)
            .expect("CVMetalTextureCache should import both P010 planes");
        assert_eq!(
            imported.planes()[0].pixel_format(),
            ImportedMetalPixelFormat::R16Unorm
        );
        assert_eq!(
            imported.planes()[1].pixel_format(),
            ImportedMetalPixelFormat::Rg16Unorm
        );
        assert_eq!(
            (
                imported.planes()[0].width(),
                imported.planes()[0].height(),
                imported.planes()[1].width(),
                imported.planes()[1].height(),
            ),
            (2, 2, 1, 1)
        );

        // The imported CVMetalTexture references must keep the source surface
        // alive after the portable frame wrapper has been released.
        drop(frame);
        let output = processor
            .submit_imported_p010_to_bgra(
                imported,
                MacMetalYuvConversion {
                    matrix: MacMetalYuvMatrix::Bt709,
                    range: code_range,
                },
            )
            .expect("the imported P010 planes should dispatch the production shader")
            .wait()
            .expect("Metal should complete P010 conversion");
        assert_eq!((output.width(), output.height()), (2, 2));
    }

    assert_eq!(processor.metrics().compute_dispatches_encoded, 2);
}

fn synthetic_p010_pixel_buffer(pixel_format: u32, white_code: u16) -> CFRetained<CVPixelBuffer> {
    let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
    let attributes = CFMutableDictionary::<CFString, CFType>::empty();
    // SAFETY: These Core Video/Core Foundation constants are process-lifetime
    // singleton objects supplied by their respective frameworks.
    unsafe {
        attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &*iosurface_properties);
        attributes.set(
            kCVPixelBufferMetalCompatibilityKey,
            kCFBooleanTrue.expect("Core Foundation should expose its true singleton"),
        );
    }

    let mut pixel_buffer_ptr = ptr::null_mut();
    // SAFETY: The attributes live through the call and the out pointer points
    // to a valid, writable local slot for Core Video's retained result.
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
    let pixel_buffer = unsafe {
        CFRetained::from_raw(
            NonNull::new(pixel_buffer_ptr).expect("Core Video returned a pixel buffer"),
        )
    };

    // SAFETY: The buffer is retained and is unlocked by `LockedPixelBuffer`.
    let lock_status =
        unsafe { CVPixelBufferLockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags(0)) };
    assert_eq!(lock_status, kCVReturnSuccess, "lock synthetic P010 planes");
    let locked = LockedPixelBuffer(&pixel_buffer);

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
    let chroma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 1) / 2;
    assert!(chroma_stride >= 2, "P010 chroma row contains one UV sample");

    for row in 0..2 {
        let row_ptr = unsafe { luma.add(row * luma_stride) };
        unsafe {
            row_ptr.write_unaligned(64 << 6);
            row_ptr.add(1).write_unaligned(white_code << 6);
        }
    }
    unsafe {
        chroma.write_unaligned(512 << 6);
        chroma.add(1).write_unaligned(512 << 6);
    }

    drop(locked);
    pixel_buffer
}

struct LockedPixelBuffer<'a>(&'a CVPixelBuffer);

impl Drop for LockedPixelBuffer<'_> {
    fn drop(&mut self) {
        // SAFETY: This guard exists only after a successful lock and drops once.
        let status = unsafe { CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags(0)) };
        assert_eq!(status, kCVReturnSuccess, "unlock synthetic P010 planes");
    }
}
