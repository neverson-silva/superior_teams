#![cfg(target_os = "macos")]

use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_platform::MacVideoEncoder;

#[test]
fn software_h264_session_initializes_and_finishes_without_capture_permission() {
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264Baseline,
        640,
        480,
        30,
        1,
        1_000_000,
        30,
        HardwareAccelerationPolicy::SoftwareOnly,
    )
    .unwrap();
    let mut encoder = MacVideoEncoder::new(config, 2, 1_048_576)
        .expect("VideoToolbox should create a software H.264 session");

    assert_ne!(
        encoder.hardware_accelerated(),
        Some(true),
        "SoftwareOnly must not select a hardware encoder"
    );
    let metrics = encoder.metrics();
    assert_eq!(metrics.frames_submitted, 0);
    assert_eq!(metrics.queue.queued, 0);
    assert_eq!(metrics.queue.capacity, 2);
    encoder
        .finish()
        .expect("session should flush and invalidate cleanly");
    encoder.finish().expect("finish should be idempotent");
}
