#![cfg(target_os = "macos")]

use std::ptr::{self, NonNull};
use std::sync::Arc;

use objc2_core_foundation::{
    CFDictionary, CFMutableDictionary, CFRetained, CFString, CFType, kCFBooleanTrue,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
    kCVReturnSuccess,
};
use superiorteams_media_core::{
    codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
    frame::PixelFormat,
};
use superiorteams_media_engine::{MacVideoDecoderRequest, MacVideoEncoderRequest, MediaEngine};
use superiorteams_media_platform::{
    ImportedMetalPixelFormat, MacCoreVideoPixelBuffer, MacMetalFrameImporter,
    MacMetalVideoProcessor, MacMetalYuvConversion, MacMetalYuvMatrix, MacMetalYuvRange,
    MacVideoDecoderOutputPixelFormat, wrap_core_video_pixel_buffer,
};

const WIDTH: usize = 64;
const HEIGHT: usize = 64;

#[test]
fn videotoolbox_hevc_main10_round_trip_decodes_native_p010_for_metal() {
    let frame = wrap_core_video_pixel_buffer(
        synthetic_p010_pixel_buffer(),
        "synthetic-p010-hevc-main10",
        "synthetic-video-toolbox-test",
        1,
        33_333_333,
    )
    .expect("Core Video should wrap the synthetic P010 input");
    let input_storage = frame
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("encoder input should retain Core Video storage");
    assert!(input_storage.is_iosurface_backed());
    assert_eq!(frame.metadata().format.pixel_format, PixelFormat::P010);
    assert_eq!(frame.metadata().format.bit_depth, 10);

    let config = VideoEncoderConfig::new(
        VideoCodec::Hevc,
        VideoCodecProfile::HevcMain10,
        WIDTH as u32,
        HEIGHT as u32,
        30,
        1,
        1_000_000,
        30,
        HardwareAccelerationPolicy::PreferHardware,
    )
    .expect("HEVC Main10 configuration should be valid");
    let engine = MediaEngine::for_host();
    let mut encoder = engine
        .video()
        .open_encoder(MacVideoEncoderRequest {
            config,
            packet_queue_capacity: 4,
            max_packet_bytes: 2 * 1024 * 1024,
        })
        .expect("VideoToolbox should create a bounded HEVC Main10 encoder");
    encoder
        .encode(&frame)
        .expect("VideoToolbox should accept a retained P010 frame");
    encoder
        .finish()
        .expect("VideoToolbox should flush the HEVC Main10 packet");
    let encoder_metrics = encoder.metrics();
    assert_eq!(encoder_metrics.frames_submitted, 1);
    assert_eq!(encoder_metrics.frames_encoded, 1);
    assert_eq!(encoder_metrics.frames_dropped, 0);
    assert_eq!(encoder_metrics.callback_errors, 0);

    let stream_config = encoder
        .stream_config()
        .expect("the encoded sample should provide HEVC parameter sets");
    let packet = encoder
        .try_next_packet()
        .expect("the encoded HEVC Main10 packet should be queued");
    assert!(packet.native_payload().is_some());
    assert_eq!(
        encoder_metrics.native_packet_bytes_wrapped,
        u64::try_from(packet.payload_len()).unwrap_or(u64::MAX)
    );
    assert!(encoder.try_next_packet().is_none());

    let mut decoder = engine
        .video()
        .open_decoder(MacVideoDecoderRequest {
            stream_config: Arc::clone(&stream_config),
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 2,
            output_pixel_format: Some(MacVideoDecoderOutputPixelFormat::P010VideoRange),
        })
        .expect("VideoToolbox should create a decoder for the Main10 stream");
    decoder
        .decode(&packet)
        .expect("VideoToolbox should decode the HEVC Main10 packet");
    decoder.finish();
    let decoded = decoder.try_next_frame().unwrap_or_else(|| {
        panic!(
            "HEVC Main10 should produce a native decoded frame; decoder metrics: {:?}; encoder metrics: {:?}",
            decoder.metrics(),
            encoder.metrics()
        )
    });
    let decoded_storage = decoded
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("decoder output should retain Core Video storage");
    assert!(decoded_storage.is_iosurface_backed());
    assert_eq!(
        (
            decoded.metadata().format.width,
            decoded.metadata().format.height
        ),
        (WIDTH as u32, HEIGHT as u32)
    );
    assert_eq!(decoded.metadata().format.pixel_format, PixelFormat::P010);
    assert_eq!(decoded.metadata().format.bit_depth, 10);

    let importer = MacMetalFrameImporter::new().expect("Metal texture cache should initialize");
    let imported = importer
        .import_frame(&decoded)
        .expect("VideoToolbox P010 output should import as native Metal planes");
    assert_eq!(
        imported.planes()[0].pixel_format(),
        ImportedMetalPixelFormat::R16Unorm
    );
    assert_eq!(
        imported.planes()[1].pixel_format(),
        ImportedMetalPixelFormat::Rg16Unorm
    );
    let output = MacMetalVideoProcessor::new()
        .expect("Metal compute should initialize")
        .submit_imported_p010_to_bgra(
            imported,
            MacMetalYuvConversion {
                matrix: MacMetalYuvMatrix::Bt709,
                range: MacMetalYuvRange::Limited,
            },
        )
        .expect("decoded P010 should run through the production compute path")
        .wait()
        .expect("Metal should complete native decoder-output conversion");
    assert_eq!(
        (output.width(), output.height()),
        (WIDTH as u32, HEIGHT as u32)
    );

    let decoder_metrics = decoder.metrics();
    assert_eq!(decoder_metrics.packets_submitted, 1);
    assert_eq!(decoder_metrics.frames_decoded, 1);
    assert_eq!(decoder_metrics.frames_dropped, 0);
    assert_eq!(decoder_metrics.callback_errors, 0);
    eprintln!(
        "HEVC Main10: encoder_hw={:?}, decoder_hw={:?}, encoded_bytes={}, decoded={:?}",
        encoder.hardware_accelerated(),
        decoder.hardware_accelerated(),
        packet.payload_len(),
        decoded.metadata().format
    );
}

fn synthetic_p010_pixel_buffer() -> CFRetained<CVPixelBuffer> {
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
            WIDTH,
            HEIGHT,
            kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
            Some(attributes.as_opaque()),
            NonNull::from(&mut pixel_buffer_ptr),
        )
    };
    assert_eq!(status, kCVReturnSuccess, "Core Video P010 allocation");
    let pixel_buffer = unsafe {
        CFRetained::from_raw(NonNull::new(pixel_buffer_ptr).expect("Core Video returned a buffer"))
    };
    let status = unsafe { CVPixelBufferLockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags(0)) };
    assert_eq!(status, kCVReturnSuccess, "lock synthetic P010 planes");
    let guard = LockedPixelBuffer(&pixel_buffer);
    let luma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 0).cast::<u16>();
    let chroma = CVPixelBufferGetBaseAddressOfPlane(&pixel_buffer, 1).cast::<u16>();
    assert!(!luma.is_null(), "P010 luma plane should be mapped");
    assert!(!chroma.is_null(), "P010 chroma plane should be mapped");
    let luma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 0) / 2;
    let chroma_stride = CVPixelBufferGetBytesPerRowOfPlane(&pixel_buffer, 1) / 2;
    for row in 0..HEIGHT {
        let row_ptr = unsafe { luma.add(row * luma_stride) };
        for column in 0..WIDTH {
            unsafe { row_ptr.add(column).write_unaligned(512 << 6) };
        }
    }
    for row in 0..HEIGHT / 2 {
        let row_ptr = unsafe { chroma.add(row * chroma_stride) };
        for column in 0..WIDTH {
            unsafe { row_ptr.add(column).write_unaligned(512 << 6) };
        }
    }
    drop(guard);
    pixel_buffer
}

struct LockedPixelBuffer<'a>(&'a CVPixelBuffer);

impl Drop for LockedPixelBuffer<'_> {
    fn drop(&mut self) {
        let status = unsafe { CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags(0)) };
        assert_eq!(status, kCVReturnSuccess, "unlock synthetic P010 buffer");
    }
}
