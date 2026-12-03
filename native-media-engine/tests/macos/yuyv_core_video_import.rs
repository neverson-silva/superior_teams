#![cfg(target_os = "macos")]

use std::ptr::{self, NonNull};

use objc2_core_foundation::{
    CFDictionary, CFMutableDictionary, CFRetained, CFString, CFType, kCFBooleanTrue,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetPlaneCount,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_422YpCbCr8_yuvs, kCVReturnSuccess,
};
use superiorteams_media_core::frame::{ColorRange, NativeResourceKind, PixelFormat};
use superiorteams_media_platform::{
    ImportedMetalPixelFormat, MacCoreVideoPixelBuffer, MacMetalCompositionRect,
    MacMetalCompositionTile, MacMetalFrameImporter, MacMetalOutputStorage, MacMetalVideoProcessor,
    MacMetalYuvConversion, MacMetalYuvMatrix, MacMetalYuvRange, wrap_core_video_pixel_buffer,
};

#[test]
fn core_video_yuvs_buffer_preserves_native_yuyv_layout_and_ownership() {
    let pixel_buffer = synthetic_yuvs_pixel_buffer(640, 480);
    let frame = wrap_core_video_pixel_buffer(
        pixel_buffer,
        "synthetic-yuvs-iosurface",
        "synthetic-test-device",
        7,
        33_333_333,
    )
    .expect("Core Video should describe the synthetic yuvs pixel buffer");

    let format = &frame.metadata().format;
    assert_eq!((format.width, format.height), (640, 480));
    assert_eq!(format.pixel_format, PixelFormat::Yuyv);
    assert_eq!(format.bit_depth, 8);
    assert_eq!(format.colorimetry.range, ColorRange::Limited);
    assert_eq!(format.planes.len(), 1);
    assert!(format.planes[0].row_stride >= 640 * 2);
    assert_eq!(format.planes[0].rows, 480);
    assert_eq!(frame.metadata().sequence, 7);
    assert_eq!(frame.metadata().timestamp_ns, 33_333_333);
    assert_eq!(
        frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    assert_eq!(
        frame
            .native_resource()
            .and_then(|resource| resource.device_identity()),
        Some("synthetic-test-device")
    );

    let actual_format = frame
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("the engine frame should retain its Core Video buffer")
        .with_pixel_buffer(|buffer| {
            assert_eq!(CVPixelBufferGetWidth(buffer), 640);
            assert_eq!(CVPixelBufferGetHeight(buffer), 480);
            assert_eq!(CVPixelBufferGetPlaneCount(buffer), 0);
            assert!(CVPixelBufferGetBytesPerRow(buffer) >= 640 * 2);
            CVPixelBufferGetPixelFormatType(buffer)
        });
    assert_eq!(actual_format, kCVPixelFormatType_422YpCbCr8_yuvs);
}

#[test]
fn synthetic_yuyv_imports_as_gbgr422_and_converts_limited_black_and_white_on_metal() {
    let pixel_buffer = synthetic_yuvs_pixel_buffer(4, 2);
    let frame = wrap_core_video_pixel_buffer(
        pixel_buffer,
        "synthetic-yuvs-metal",
        "synthetic-test-device",
        1,
        1,
    )
    .expect("Core Video should describe the synthetic yuvs pixel buffer");
    let importer = MacMetalFrameImporter::new().expect("Metal should be available");
    let imported = importer
        .import_frame(&frame)
        .expect("Core Video should import yuvs as Metal GBGR422");
    assert_eq!(imported.planes().len(), 1);
    assert_eq!(
        imported.planes()[0].pixel_format(),
        ImportedMetalPixelFormat::Gbgr422
    );
    assert_eq!(
        (imported.planes()[0].width(), imported.planes()[0].height()),
        (4, 2)
    );

    let processor = MacMetalVideoProcessor::new().expect("Metal compute should be available");
    let output = processor
        .create_output_texture(4, 2, MacMetalOutputStorage::SharedForDiagnostics)
        .expect("create diagnostic BGRA output");
    let command_buffer = processor.new_command_buffer();
    processor
        .encode_yuyv_to_bgra(
            imported.planes()[0].texture(),
            &output,
            &command_buffer,
            MacMetalYuvConversion {
                matrix: MacMetalYuvMatrix::Bt601,
                range: superiorteams_media_platform::MacMetalYuvRange::Limited,
            },
        )
        .expect("Metal should encode YUYV-to-BGRA compute");
    command_buffer.commit();
    command_buffer.wait_until_completed();

    let black = output
        .diagnostic_bgra_pixel(0, 0)
        .expect("shared diagnostic texture exposes its backing pixel");
    let white = output
        .diagnostic_bgra_pixel(1, 0)
        .expect("shared diagnostic texture exposes its backing pixel");
    assert!(black[..3].iter().all(|channel| *channel <= 1));
    assert_eq!(black[3], 255);
    assert!(white[..3].iter().all(|channel| *channel >= 254));
    assert_eq!(white[3], 255);
    assert_eq!(processor.metrics().compute_dispatches_encoded, 1);
}

#[test]
fn synthetic_yuyv_frames_compose_into_one_private_metal_texture() {
    let importer = MacMetalFrameImporter::new().expect("Metal should be available");
    let first = wrap_core_video_pixel_buffer(
        synthetic_yuvs_pixel_buffer(4, 2),
        "synthetic-yuvs-composition-left",
        "synthetic-test-device",
        1,
        1,
    )
    .expect("Core Video should describe the first synthetic yuvs pixel buffer");
    let second = wrap_core_video_pixel_buffer(
        synthetic_yuvs_pixel_buffer(4, 2),
        "synthetic-yuvs-composition-right",
        "synthetic-test-device",
        2,
        2,
    )
    .expect("Core Video should describe the second synthetic yuvs pixel buffer");
    let first = importer
        .import_frame(&first)
        .expect("first synthetic YUYV frame should import");
    let second = importer
        .import_frame(&second)
        .expect("second synthetic YUYV frame should import");
    let processor = MacMetalVideoProcessor::new().expect("Metal compositor should initialize");
    let conversion = MacMetalYuvConversion {
        matrix: MacMetalYuvMatrix::Bt601,
        range: MacMetalYuvRange::Limited,
    };

    let submission = processor
        .submit_video_composition(
            8,
            2,
            vec![
                MacMetalCompositionTile {
                    frame: first,
                    destination: MacMetalCompositionRect {
                        x: 0,
                        y: 0,
                        width: 4,
                        height: 2,
                    },
                    conversion,
                },
                MacMetalCompositionTile {
                    frame: second,
                    destination: MacMetalCompositionRect {
                        x: 4,
                        y: 0,
                        width: 4,
                        height: 2,
                    },
                    conversion,
                },
            ],
        )
        .expect("two imported YUYV frames should compose directly on the GPU");
    let output = submission
        .wait()
        .expect("Metal should complete both YUYV tile dispatches");

    assert_eq!((output.width(), output.height()), (8, 2));
    assert_eq!(
        processor.composition_metrics(),
        superiorteams_media_platform::MacMetalCompositionMetrics {
            compositions_submitted: 1,
            tiles_submitted: 2,
            compute_dispatches_submitted: 3,
            gpu_blits_submitted: 0,
        }
    );
    assert_eq!(processor.metrics().compute_dispatches_encoded, 3);
    assert_eq!(processor.metrics().frames_in_flight, 0);
}

fn synthetic_yuvs_pixel_buffer(width: usize, height: usize) -> CFRetained<CVPixelBuffer> {
    let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
    let attributes = CFMutableDictionary::<CFString, CFType>::empty();
    // SAFETY: Core Video's IOSurface properties key is a process-lifetime constant.
    unsafe {
        attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &*iosurface_properties);
        attributes.set(
            kCVPixelBufferMetalCompatibilityKey,
            kCFBooleanTrue.expect("Core Foundation should expose its true singleton"),
        );
    }

    let mut pixel_buffer_ptr = ptr::null_mut();
    // SAFETY: The attributes live through the call and the out pointer addresses
    // a writable local slot for Core Video's retained result.
    let status = unsafe {
        CVPixelBufferCreate(
            None,
            width,
            height,
            kCVPixelFormatType_422YpCbCr8_yuvs,
            Some(attributes.as_opaque()),
            NonNull::from(&mut pixel_buffer_ptr),
        )
    };
    assert_eq!(status, kCVReturnSuccess, "Core Video yuvs allocation");

    // SAFETY: Core Video returned one retained object on success.
    let pixel_buffer = unsafe {
        CFRetained::from_raw(
            NonNull::new(pixel_buffer_ptr).expect("Core Video returned a pixel buffer"),
        )
    };
    let lock_status =
        unsafe { CVPixelBufferLockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags(0)) };
    assert_eq!(lock_status, kCVReturnSuccess, "lock synthetic yuvs buffer");
    let base = CVPixelBufferGetBaseAddress(&pixel_buffer).cast::<u8>();
    assert!(
        !base.is_null(),
        "packed YUYV buffer should expose its base address"
    );
    let row_stride = CVPixelBufferGetBytesPerRow(&pixel_buffer);
    assert!(
        row_stride >= width * 2,
        "YUYV row should hold two bytes per pixel"
    );
    for y in 0..height {
        let row = unsafe { base.add(y * row_stride) };
        for x in (0..width).step_by(2) {
            let pair = unsafe { row.add(x * 2) };
            unsafe {
                pair.write(16); // Y0: limited-range black
                pair.add(1).write(128); // Cb
                pair.add(2).write(235); // Y1: limited-range white
                pair.add(3).write(128); // Cr
            }
        }
    }
    let unlock_status =
        unsafe { CVPixelBufferUnlockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags(0)) };
    assert_eq!(
        unlock_status, kCVReturnSuccess,
        "unlock synthetic yuvs buffer"
    );
    pixel_buffer
}
