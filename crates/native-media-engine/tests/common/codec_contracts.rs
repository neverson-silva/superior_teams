use std::{any::Any, sync::Arc};
use superiorteams_media_core::codec::{
    EncodedVideoPacket, EncodedVideoPacketError, EncodedVideoPacketMetadata,
    EncodedVideoPacketQueue, EncodedVideoPacketQueueError, EncodedVideoPacketQueuePushErrorKind,
    EncodedVideoStreamConfig, EncodedVideoStreamConfigError, HardwareAccelerationPolicy,
    NativeEncodedVideoParameterSets, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
    VideoEncoderConfigError,
};

struct TestNativeParameterSets(Vec<Vec<u8>>);

impl NativeEncodedVideoParameterSets for TestNativeParameterSets {
    fn parameter_set_count(&self) -> usize {
        self.0.len()
    }

    fn parameter_set(&self, index: usize) -> Option<&[u8]> {
        self.0.get(index).map(Vec::as_slice)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn packet(sequence: u64, bytes: Vec<u8>) -> EncodedVideoPacket {
    EncodedVideoPacket::new(
        EncodedVideoPacketMetadata {
            sequence,
            timestamp_ns: sequence * 33_333_333,
            duration_ns: 33_333_333,
            keyframe: Some(sequence == 0),
        },
        bytes,
    )
    .unwrap()
}

#[test]
fn encoded_video_stream_config_accepts_complete_avc_and_hevc_parameter_sets() {
    let avc = EncodedVideoStreamConfig::new(
        VideoCodec::H264,
        1280,
        720,
        4,
        vec![vec![0x67, 0x64], vec![0x68, 0xee]],
    )
    .unwrap();
    let hevc = EncodedVideoStreamConfig::new(
        VideoCodec::Hevc,
        1920,
        1080,
        4,
        vec![vec![0x40, 0x01], vec![0x42, 0x01], vec![0x44, 0x01]],
    )
    .unwrap();

    assert_eq!(avc.codec(), VideoCodec::H264);
    assert_eq!(avc.parameter_sets().len(), 2);
    assert_eq!(hevc.codec(), VideoCodec::Hevc);
    assert_eq!(hevc.parameter_sets().len(), 3);
}

#[test]
fn native_video_parameter_sets_remain_borrowed_when_config_is_cloned() {
    let native_sets = Arc::new(TestNativeParameterSets(vec![
        vec![0x67, 0x64],
        vec![0x68, 0xee],
    ]));
    let expected_sps = native_sets.0[0].as_ptr();
    let config =
        EncodedVideoStreamConfig::from_native(VideoCodec::H264, 1280, 720, 4, native_sets).unwrap();

    let cloned = config.clone();
    assert_eq!(config.parameter_set(0).unwrap().as_ptr(), expected_sps);
    assert_eq!(cloned.parameter_set(0).unwrap().as_ptr(), expected_sps);
    assert!(config.native_parameter_sets_owner().is_some());
    assert_eq!(cloned.parameter_set(1), Some(&[0x68, 0xee][..]));
}

#[test]
fn encoded_video_stream_config_rejects_incomplete_parameter_sets_and_bad_lengths() {
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 480, 4, vec![vec![0x67, 0x64]]),
        Err(EncodedVideoStreamConfigError::IncompleteParameterSets)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(
            VideoCodec::Hevc,
            640,
            480,
            4,
            vec![vec![0x40, 0x01], vec![0x42, 0x01]],
        ),
        Err(EncodedVideoStreamConfigError::IncompleteParameterSets)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 480, 0, vec![vec![0x67], vec![0x68]],),
        Err(EncodedVideoStreamConfigError::InvalidNalLengthField)
    );
}

#[test]
fn encoded_video_stream_config_rejects_each_size_and_parameter_set_boundary() {
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 0, 480, 4, vec![]),
        Err(EncodedVideoStreamConfigError::ZeroDimensions)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 0, 4, vec![]),
        Err(EncodedVideoStreamConfigError::ZeroDimensions)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 480, 5, vec![vec![0x67], vec![0x68]],),
        Err(EncodedVideoStreamConfigError::InvalidNalLengthField)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 480, 4, vec![]),
        Err(EncodedVideoStreamConfigError::MissingParameterSets)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 480, 4, vec![vec![]]),
        Err(EncodedVideoStreamConfigError::MissingParameterSets)
    );

    let oversized_parameter_set = vec![0x67; 1024 * 1024 + 1];
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 480, 4, vec![oversized_parameter_set],),
        Err(EncodedVideoStreamConfigError::ParameterSetTooLarge)
    );
}

#[test]
fn encoded_video_stream_config_covers_missing_avc_and_hevc_parameter_types() {
    assert_eq!(
        EncodedVideoStreamConfig::new(VideoCodec::H264, 640, 480, 4, vec![vec![0x01, 0x02]]),
        Err(EncodedVideoStreamConfigError::IncompleteParameterSets)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(
            VideoCodec::Hevc,
            640,
            480,
            4,
            vec![vec![0x42, 0x01], vec![0x44, 0x01]],
        ),
        Err(EncodedVideoStreamConfigError::IncompleteParameterSets)
    );
    assert_eq!(
        EncodedVideoStreamConfig::new(
            VideoCodec::Hevc,
            640,
            480,
            4,
            vec![vec![0x40, 0x01], vec![0x44, 0x01]],
        ),
        Err(EncodedVideoStreamConfigError::IncompleteParameterSets)
    );
}

#[test]
fn encoder_configuration_preserves_codec_profile_and_runtime_policy() {
    let config = VideoEncoderConfig::new(
        VideoCodec::H264,
        VideoCodecProfile::H264High,
        1920,
        1080,
        30,
        1,
        4_000_000,
        60,
        HardwareAccelerationPolicy::RequireHardware,
    )
    .unwrap();

    assert_eq!(config.codec, VideoCodec::H264);
    assert_eq!(config.profile, VideoCodecProfile::H264High);
    assert_eq!(
        config.acceleration,
        HardwareAccelerationPolicy::RequireHardware
    );
}

#[test]
fn encoder_configuration_rejects_invalid_geometry_rate_and_limits() {
    let base = || {
        VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            640,
            480,
            30,
            1,
            1_000_000,
            30,
            HardwareAccelerationPolicy::PreferHardware,
        )
    };

    assert_eq!(
        VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            0,
            480,
            30,
            1,
            1_000_000,
            30,
            HardwareAccelerationPolicy::PreferHardware,
        ),
        Err(VideoEncoderConfigError::ZeroDimensions)
    );
    assert_eq!(
        VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            640,
            480,
            30,
            0,
            1_000_000,
            30,
            HardwareAccelerationPolicy::PreferHardware,
        ),
        Err(VideoEncoderConfigError::InvalidFrameRate)
    );
    assert_eq!(
        VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            640,
            480,
            30,
            1,
            0,
            30,
            HardwareAccelerationPolicy::PreferHardware,
        ),
        Err(VideoEncoderConfigError::ZeroBitrate)
    );
    assert_eq!(
        VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            640,
            480,
            30,
            1,
            1_000_000,
            0,
            HardwareAccelerationPolicy::PreferHardware,
        ),
        Err(VideoEncoderConfigError::ZeroKeyframeInterval)
    );
    assert!(base().is_ok());
}

#[test]
fn encoder_configuration_rejects_zero_height_and_out_of_range_frame_rates() {
    let config = |width, height, numerator, denominator| {
        VideoEncoderConfig::new(
            VideoCodec::H264,
            VideoCodecProfile::H264Baseline,
            width,
            height,
            numerator,
            denominator,
            1_000_000,
            30,
            HardwareAccelerationPolicy::PreferHardware,
        )
    };

    assert_eq!(
        config(640, 0, 30, 1),
        Err(VideoEncoderConfigError::ZeroDimensions)
    );
    assert_eq!(
        config(640, 480, 0, 1),
        Err(VideoEncoderConfigError::InvalidFrameRate)
    );
    assert_eq!(
        config(640, 480, i32::MAX as u32 + 1, 1),
        Err(VideoEncoderConfigError::FrameRateOutOfRange)
    );
    assert_eq!(
        config(640, 480, 30, i32::MAX as u32 + 1),
        Err(VideoEncoderConfigError::FrameRateOutOfRange)
    );
}

#[test]
fn encoder_configuration_rejects_profile_for_another_codec() {
    assert_eq!(
        VideoEncoderConfig::new(
            VideoCodec::Hevc,
            VideoCodecProfile::H264High,
            1280,
            720,
            30,
            1,
            2_000_000,
            60,
            HardwareAccelerationPolicy::PreferHardware,
        ),
        Err(VideoEncoderConfigError::ProfileDoesNotMatchCodec {
            codec: VideoCodec::Hevc,
            profile: VideoCodecProfile::H264High,
        })
    );
}

#[test]
fn encoded_packet_rejects_empty_payload_and_preserves_timing() {
    let metadata = EncodedVideoPacketMetadata {
        sequence: 4,
        timestamp_ns: 50_000,
        duration_ns: 20_000,
        keyframe: None,
    };
    assert_eq!(
        EncodedVideoPacket::new(metadata, Vec::new()).err(),
        Some(EncodedVideoPacketError::EmptyPayload)
    );
    let encoded = EncodedVideoPacket::new(metadata, vec![1, 2, 3]).unwrap();
    assert_eq!(encoded.metadata, metadata);
    assert_eq!(encoded.data(), Some(&[1, 2, 3][..]));
}

#[test]
fn encoded_packet_queue_bounds_count_and_packet_bytes() {
    assert_eq!(
        EncodedVideoPacketQueue::new(0, 8).err(),
        Some(EncodedVideoPacketQueueError::ZeroCapacity)
    );
    assert_eq!(
        EncodedVideoPacketQueue::new(2, 0).err(),
        Some(EncodedVideoPacketQueueError::ZeroMaximumPacketBytes)
    );

    let queue = EncodedVideoPacketQueue::new(1, 3).unwrap();
    queue.try_push(packet(1, vec![1, 2, 3])).unwrap();
    let full = queue.try_push(packet(2, vec![4])).unwrap_err();
    assert_eq!(full.kind, EncodedVideoPacketQueuePushErrorKind::Full);
    assert_eq!(full.packet.data(), Some(&[4][..]));

    let oversized = queue.try_push(packet(3, vec![4, 5, 6, 7])).unwrap_err();
    assert_eq!(
        oversized.kind,
        EncodedVideoPacketQueuePushErrorKind::PacketTooLarge {
            actual: 4,
            maximum: 3,
        }
    );
    assert_eq!(oversized.packet.data(), Some(&[4, 5, 6, 7][..]));
    assert_eq!(queue.try_pop().unwrap().metadata.sequence, 1);
    assert!(queue.try_pop().is_none());
    assert_eq!(
        queue.metrics(),
        superiorteams_media_core::codec::EncodedVideoPacketQueueMetrics {
            accepted: 1,
            full: 1,
            oversized: 1,
            accepted_bytes: 3,
            queued: 0,
            capacity: 1,
            max_packet_bytes: 3,
        }
    );
}
