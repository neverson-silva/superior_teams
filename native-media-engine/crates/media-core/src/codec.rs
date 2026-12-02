//! Platform-neutral video codec contracts and bounded encoded-packet handoff.

use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_queue::ArrayQueue;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum VideoCodec {
    H264,
    Hevc,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum VideoCodecProfile {
    H264Baseline,
    H264Main,
    H264High,
    HevcMain,
    HevcMain10,
}

impl VideoCodecProfile {
    pub fn codec(self) -> VideoCodec {
        match self {
            Self::H264Baseline | Self::H264Main | Self::H264High => VideoCodec::H264,
            Self::HevcMain | Self::HevcMain10 => VideoCodec::Hevc,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HardwareAccelerationPolicy {
    /// Ask the platform to use hardware when available and accept its explicit
    /// software fallback if the device cannot provide it.
    PreferHardware,
    /// Reject session creation unless the platform confirms hardware use.
    RequireHardware,
    /// Request a software encoder even if hardware is available.
    SoftwareOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VideoEncoderConfig {
    pub codec: VideoCodec,
    pub profile: VideoCodecProfile,
    pub width: u32,
    pub height: u32,
    pub frame_rate_numerator: u32,
    pub frame_rate_denominator: u32,
    pub target_bitrate_bps: u32,
    pub keyframe_interval: u32,
    pub acceleration: HardwareAccelerationPolicy,
}

impl VideoEncoderConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        codec: VideoCodec,
        profile: VideoCodecProfile,
        width: u32,
        height: u32,
        frame_rate_numerator: u32,
        frame_rate_denominator: u32,
        target_bitrate_bps: u32,
        keyframe_interval: u32,
        acceleration: HardwareAccelerationPolicy,
    ) -> Result<Self, VideoEncoderConfigError> {
        if width == 0 || height == 0 {
            return Err(VideoEncoderConfigError::ZeroDimensions);
        }
        if frame_rate_numerator == 0 || frame_rate_denominator == 0 {
            return Err(VideoEncoderConfigError::InvalidFrameRate);
        }
        if frame_rate_numerator > i32::MAX as u32 || frame_rate_denominator > i32::MAX as u32 {
            return Err(VideoEncoderConfigError::FrameRateOutOfRange);
        }
        if target_bitrate_bps == 0 {
            return Err(VideoEncoderConfigError::ZeroBitrate);
        }
        if keyframe_interval == 0 {
            return Err(VideoEncoderConfigError::ZeroKeyframeInterval);
        }
        if profile.codec() != codec {
            return Err(VideoEncoderConfigError::ProfileDoesNotMatchCodec { codec, profile });
        }
        Ok(Self {
            codec,
            profile,
            width,
            height,
            frame_rate_numerator,
            frame_rate_denominator,
            target_bitrate_bps,
            keyframe_interval,
            acceleration,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoEncoderConfigError {
    ZeroDimensions,
    InvalidFrameRate,
    FrameRateOutOfRange,
    ZeroBitrate,
    ZeroKeyframeInterval,
    ProfileDoesNotMatchCodec {
        codec: VideoCodec,
        profile: VideoCodecProfile,
    },
}

impl std::fmt::Display for VideoEncoderConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroDimensions => formatter.write_str("encoder dimensions must be non-zero"),
            Self::InvalidFrameRate => {
                formatter.write_str("encoder frame-rate numerator and denominator must be non-zero")
            }
            Self::FrameRateOutOfRange => {
                formatter.write_str("encoder frame rate exceeds the platform timescale range")
            }
            Self::ZeroBitrate => formatter.write_str("encoder target bitrate must be non-zero"),
            Self::ZeroKeyframeInterval => {
                formatter.write_str("encoder keyframe interval must be non-zero")
            }
            Self::ProfileDoesNotMatchCodec { codec, profile } => write!(
                formatter,
                "profile {profile:?} is incompatible with codec {codec:?}"
            ),
        }
    }
}

impl std::error::Error for VideoEncoderConfigError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EncodedVideoPacketMetadata {
    pub sequence: u64,
    /// Monotonic presentation timestamp in nanoseconds.
    pub timestamp_ns: u64,
    pub duration_ns: u64,
    /// `None` means the platform did not provide a reliable sync-sample flag.
    pub keyframe: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncodedVideoPacket {
    pub metadata: EncodedVideoPacketMetadata,
    data: Vec<u8>,
}

impl EncodedVideoPacket {
    pub fn new(
        metadata: EncodedVideoPacketMetadata,
        data: Vec<u8>,
    ) -> Result<Self, EncodedVideoPacketError> {
        if data.is_empty() {
            return Err(EncodedVideoPacketError::EmptyPayload);
        }
        Ok(Self { metadata, data })
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodedVideoPacketError {
    EmptyPayload,
}

impl std::fmt::Display for EncodedVideoPacketError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyPayload => formatter.write_str("encoded video packet payload is empty"),
        }
    }
}

impl std::error::Error for EncodedVideoPacketError {}

/// Codec initialization data required to decode length-prefixed AVC/HEVC
/// samples. Parameter sets are copied from the platform format description so
/// a decoder can be constructed without retaining an OS-owned media object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncodedVideoStreamConfig {
    codec: VideoCodec,
    width: u32,
    height: u32,
    /// Number of bytes used to prefix each NAL unit in encoded samples.
    nal_unit_length_bytes: u8,
    parameter_sets: Vec<Vec<u8>>,
}

impl EncodedVideoStreamConfig {
    pub fn new(
        codec: VideoCodec,
        width: u32,
        height: u32,
        nal_unit_length_bytes: u8,
        parameter_sets: Vec<Vec<u8>>,
    ) -> Result<Self, EncodedVideoStreamConfigError> {
        if width == 0 || height == 0 {
            return Err(EncodedVideoStreamConfigError::ZeroDimensions);
        }
        if !(1..=4).contains(&nal_unit_length_bytes) {
            return Err(EncodedVideoStreamConfigError::InvalidNalLengthField);
        }
        if parameter_sets.is_empty() || parameter_sets.iter().any(Vec::is_empty) {
            return Err(EncodedVideoStreamConfigError::MissingParameterSets);
        }
        if parameter_sets.iter().any(|set| set.len() > 1024 * 1024) {
            return Err(EncodedVideoStreamConfigError::ParameterSetTooLarge);
        }

        let has_parameter_set = |kind| {
            parameter_sets.iter().any(|set| match codec {
                VideoCodec::H264 => set.first().is_some_and(|byte| byte & 0x1f == kind),
                VideoCodec::Hevc => set.first().is_some_and(|byte| (byte >> 1) & 0x3f == kind),
            })
        };
        let complete = match codec {
            VideoCodec::H264 => has_parameter_set(7) && has_parameter_set(8),
            VideoCodec::Hevc => {
                has_parameter_set(32) && has_parameter_set(33) && has_parameter_set(34)
            }
        };
        if !complete {
            return Err(EncodedVideoStreamConfigError::IncompleteParameterSets);
        }

        Ok(Self {
            codec,
            width,
            height,
            nal_unit_length_bytes,
            parameter_sets,
        })
    }

    pub fn parameter_sets(&self) -> &[Vec<u8>] {
        &self.parameter_sets
    }

    pub fn codec(&self) -> VideoCodec {
        self.codec
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn nal_unit_length_bytes(&self) -> u8 {
        self.nal_unit_length_bytes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodedVideoStreamConfigError {
    ZeroDimensions,
    InvalidNalLengthField,
    MissingParameterSets,
    IncompleteParameterSets,
    ParameterSetTooLarge,
}

impl std::fmt::Display for EncodedVideoStreamConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroDimensions => formatter.write_str("stream dimensions must be non-zero"),
            Self::InvalidNalLengthField => {
                formatter.write_str("NAL length field must be between one and four bytes")
            }
            Self::MissingParameterSets => {
                formatter.write_str("stream codec parameter sets are missing or empty")
            }
            Self::IncompleteParameterSets => {
                formatter.write_str("stream is missing required codec parameter sets")
            }
            Self::ParameterSetTooLarge => {
                formatter.write_str("codec parameter set exceeds the one MiB limit")
            }
        }
    }
}

impl std::error::Error for EncodedVideoStreamConfigError {}

/// Fixed-capacity encoded-packet queue with a per-packet byte ceiling.
///
/// This bounds retained bitstream memory even when encoder output is delayed or
/// the consumer is temporarily slower than capture.
pub struct EncodedVideoPacketQueue {
    packets: ArrayQueue<EncodedVideoPacket>,
    max_packet_bytes: usize,
    accepted: AtomicU64,
    full: AtomicU64,
    oversized: AtomicU64,
    accepted_bytes: AtomicU64,
}

impl EncodedVideoPacketQueue {
    pub fn new(
        capacity: usize,
        max_packet_bytes: usize,
    ) -> Result<Self, EncodedVideoPacketQueueError> {
        if capacity == 0 {
            return Err(EncodedVideoPacketQueueError::ZeroCapacity);
        }
        if max_packet_bytes == 0 {
            return Err(EncodedVideoPacketQueueError::ZeroMaximumPacketBytes);
        }
        Ok(Self {
            packets: ArrayQueue::new(capacity),
            max_packet_bytes,
            accepted: AtomicU64::new(0),
            full: AtomicU64::new(0),
            oversized: AtomicU64::new(0),
            accepted_bytes: AtomicU64::new(0),
        })
    }

    pub fn try_push(
        &self,
        packet: EncodedVideoPacket,
    ) -> Result<(), EncodedVideoPacketQueuePushError> {
        if packet.data.len() > self.max_packet_bytes {
            self.oversized.fetch_add(1, Ordering::Relaxed);
            return Err(EncodedVideoPacketQueuePushError {
                kind: EncodedVideoPacketQueuePushErrorKind::PacketTooLarge {
                    actual: packet.data.len(),
                    maximum: self.max_packet_bytes,
                },
                packet,
            });
        }
        let bytes = packet.data.len() as u64;
        match self.packets.push(packet) {
            Ok(()) => {
                self.accepted.fetch_add(1, Ordering::Relaxed);
                self.accepted_bytes.fetch_add(bytes, Ordering::Relaxed);
                Ok(())
            }
            Err(packet) => {
                self.full.fetch_add(1, Ordering::Relaxed);
                Err(EncodedVideoPacketQueuePushError {
                    kind: EncodedVideoPacketQueuePushErrorKind::Full,
                    packet,
                })
            }
        }
    }

    pub fn try_pop(&self) -> Option<EncodedVideoPacket> {
        self.packets.pop()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn metrics(&self) -> EncodedVideoPacketQueueMetrics {
        EncodedVideoPacketQueueMetrics {
            accepted: self.accepted.load(Ordering::Relaxed),
            full: self.full.load(Ordering::Relaxed),
            oversized: self.oversized.load(Ordering::Relaxed),
            accepted_bytes: self.accepted_bytes.load(Ordering::Relaxed),
            queued: self.packets.len(),
            capacity: self.packets.capacity(),
            max_packet_bytes: self.max_packet_bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EncodedVideoPacketQueueMetrics {
    pub accepted: u64,
    pub full: u64,
    pub oversized: u64,
    pub accepted_bytes: u64,
    pub queued: usize,
    pub capacity: usize,
    pub max_packet_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodedVideoPacketQueueError {
    ZeroCapacity,
    ZeroMaximumPacketBytes,
}

impl std::fmt::Display for EncodedVideoPacketQueueError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroCapacity => {
                formatter.write_str("encoded packet queue capacity must be non-zero")
            }
            Self::ZeroMaximumPacketBytes => {
                formatter.write_str("encoded packet byte limit must be non-zero")
            }
        }
    }
}

impl std::error::Error for EncodedVideoPacketQueueError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodedVideoPacketQueuePushErrorKind {
    Full,
    PacketTooLarge { actual: usize, maximum: usize },
}

#[derive(Debug)]
pub struct EncodedVideoPacketQueuePushError {
    pub kind: EncodedVideoPacketQueuePushErrorKind,
    pub packet: EncodedVideoPacket,
}
