#![cfg(target_os = "macos")]

use std::{ffi::c_void, ptr, ptr::NonNull};

use objc2_core_video::{
    CVPixelBufferCreateWithBytes, CVPixelBufferReleaseBytesCallback, kCVPixelFormatType_32BGRA,
    kCVReturnSuccess,
};
use superiorteams_media_core::{
    codec::{HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig},
    frame::PixelFormat,
};
use superiorteams_media_platform::{
    MacCoreVideoPixelBuffer, MacMetalFrameImportError, MacMetalFrameImporter, MacVideoEncoder,
    MacVideoEncoderError, MacVideoEncoderRequest, wrap_core_video_pixel_buffer,
};

const WIDTH: usize = 64;
const HEIGHT: usize = 64;

#[test]
fn metal_import_rejects_cpu_backed_pixel_buffer_without_copy_fallback() {
    let frame = cpu_backed_frame();
    let storage = core_video_storage(&frame);
    assert!(!storage.is_iosurface_backed());

    let importer = MacMetalFrameImporter::new().expect("Metal device should be available");
    let result = importer.import_frame(&frame);
    assert!(matches!(
        result,
        Err(MacMetalFrameImportError::PixelBufferNotIOSurfaceBacked)
    ));
}

#[test]
fn videotoolbox_encoder_rejects_cpu_backed_pixel_buffer_before_submission() {
    let frame = cpu_backed_frame();
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        WIDTH as u32,
        HEIGHT as u32,
        30,
        1,
        500_000,
        30,
        HardwareAccelerationPolicy::SoftwareOnly,
    )
    .expect("encoder configuration should be valid")
    .with_input_pixel_format(PixelFormat::Bgra8);
    let request = MacVideoEncoderRequest {
        config,
        packet_queue_capacity: 2,
        max_packet_bytes: 1024 * 1024,
    };
    assert!(matches!(
        request.negotiate_native_input(&frame),
        Err(MacVideoEncoderError::InputPixelBufferNotIOSurfaceBacked)
    ));
    let mut encoder = MacVideoEncoder::new(config, 2, 1024 * 1024)
        .expect("VideoToolbox should create a software H.264 session");

    assert!(matches!(
        encoder.encode(&frame),
        Err(MacVideoEncoderError::InputPixelBufferNotIOSurfaceBacked)
    ));
    assert_eq!(encoder.metrics().frames_submitted, 0);
}

fn core_video_storage(
    frame: &superiorteams_media_core::frame::VideoFrame,
) -> &MacCoreVideoPixelBuffer {
    frame
        .native_resource()
        .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
        .expect("frame should retain the Mac Core Video wrapper")
}

fn cpu_backed_frame() -> superiorteams_media_core::frame::VideoFrame {
    let mut pixels = Box::new(vec![0_u8; WIDTH * HEIGHT * 4]);
    let base_address = NonNull::new(pixels.as_mut_ptr().cast::<c_void>())
        .expect("pixel allocation should not be null");
    let release_refcon = Box::into_raw(pixels).cast::<c_void>();
    let release_callback: CVPixelBufferReleaseBytesCallback = Some(release_pixel_bytes);
    let mut raw_buffer = ptr::null_mut();
    // SAFETY: The boxed Vec owns the backing bytes until Core Video invokes
    // the release callback. The callback reclaims exactly that Box once.
    let status = unsafe {
        CVPixelBufferCreateWithBytes(
            None,
            WIDTH,
            HEIGHT,
            kCVPixelFormatType_32BGRA,
            base_address,
            WIDTH * 4,
            release_callback,
            release_refcon,
            None,
            NonNull::from(&mut raw_buffer),
        )
    };
    if status != kCVReturnSuccess {
        // SAFETY: On creation failure Core Video did not take ownership of the
        // refcon; release it here. The release callback is for successful buffers.
        unsafe { drop(Box::from_raw(release_refcon.cast::<Vec<u8>>())) };
        panic!("Core Video CPU-backed buffer creation failed ({status})");
    }
    let raw_buffer = NonNull::new(raw_buffer).expect("Core Video should return a pixel buffer");
    // SAFETY: CVPixelBufferCreateWithBytes returns a +1 retained pixel buffer.
    let pixel_buffer = unsafe { objc2_core_foundation::CFRetained::from_raw(raw_buffer) };
    wrap_core_video_pixel_buffer(
        pixel_buffer,
        "cpu-backed-test-frame",
        "external-test-memory",
        1,
        33_333_333,
    )
    .expect("Core Video should wrap the test pixel buffer")
}

unsafe extern "C-unwind" fn release_pixel_bytes(
    release_refcon: *mut c_void,
    _base_address: *const c_void,
) {
    if !release_refcon.is_null() {
        // SAFETY: The test transferred one Box<Vec<u8>> as this refcon.
        unsafe { drop(Box::from_raw(release_refcon.cast::<Vec<u8>>())) };
    }
}
