#![cfg(target_os = "macos")]

use objc2_core_video::kCVReturnWouldExceedAllocationThreshold as POOL_THRESHOLD_EXCEEDED;
use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_engine::{
    MacVideoEncoderInputRoute, MacVideoEncoderRequest, NativeMediaEngine,
};
use superiorteams_media_platform::{
    MacCoreVideoOutputPoolError, MacVideoEncoder, MacVideoEncoderError,
};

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

#[test]
fn encoder_reopen_uses_new_geometry_and_pool_recycles_at_its_limit() {
    let engine = NativeMediaEngine::for_host();
    let video = engine.video();
    let mut previous_frame = None;
    for (width, height, fps) in [(64, 64, 24), (96, 64, 30)] {
        let config = VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Main,
            width,
            height,
            fps,
            1,
            1_000_000,
            60,
            HardwareAccelerationPolicy::SoftwareOnly,
        )
        .unwrap()
        .with_input_pixel_format(PixelFormat::Bgra8);
        let request = MacVideoEncoderRequest {
            config,
            packet_queue_capacity: 2,
            max_packet_bytes: 1024 * 1024,
        };
        let mut encoder = video.open_encoder(request).unwrap();
        if let Some(stale) = &previous_frame {
            assert!(matches!(
                request.negotiate_native_input(stale),
                Err(MacVideoEncoderError::FrameDimensionsMismatch { .. })
            ));
            assert!(matches!(
                video.submit_encoder_frame(&mut encoder, stale),
                Err(MacVideoEncoderError::FrameDimensionsMismatch { .. })
            ));
        }
        let pool = video.create_encoder_frame_pool(&encoder, 2).unwrap();
        let first = pool.create_frame(1, 1_000_000_000).unwrap();
        let second = pool.create_frame(2, 1_050_000_000).unwrap();
        assert!(matches!(
            pool.create_frame(3, 1_100_000_000),
            Err(MacCoreVideoOutputPoolError::BufferAllocation(
                POOL_THRESHOLD_EXCEEDED
            ))
        ));
        drop(second);
        let reused = pool.create_frame(3, 1_100_000_000).unwrap();
        assert_eq!(
            (
                reused.metadata().format.width,
                reused.metadata().format.height
            ),
            (width, height)
        );
        let (_, route) = request.negotiate_native_input(&first).unwrap();
        assert_eq!(route, MacVideoEncoderInputRoute::Direct);
        let mut wrong_request = request;
        wrong_request.config.input_pixel_format = Some(PixelFormat::Nv12);
        assert!(matches!(
            wrong_request.negotiate_native_input(&first),
            Err(MacVideoEncoderError::InputPixelFormatMismatch { .. })
        ));
        video.submit_encoder_frame(&mut encoder, &first).unwrap();
        video.finish_encoder(&mut encoder).unwrap();
        video.finish_encoder(&mut encoder).unwrap();
        let packet = video.try_next_encoded_packet(&encoder).unwrap();
        assert_eq!(packet.metadata.sequence, 1);
        assert_eq!(packet.metadata.duration_ns, 1_000_000_000 / u64::from(fps));
        assert!(packet.native_payload().is_some());
        assert!(matches!(
            video.submit_encoder_frame(&mut encoder, &reused),
            Err(MacVideoEncoderError::AlreadyFinished)
        ));
        previous_frame = Some(first);
    }
}
