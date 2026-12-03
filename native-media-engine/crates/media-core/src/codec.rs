//! Platform-neutral video codec contracts and bounded encoded-packet handoff.

use std::{
    any::Any,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::frame::PixelFormat;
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
    /// Optional native encoder input format request. Leaving it unset keeps
    /// platform negotiation unchanged; GPU output pipelines may request a
    /// pixel format accepted directly by the selected native encoder.
    pub input_pixel_format: Option<PixelFormat>,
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
            input_pixel_format: None,
            frame_rate_numerator,
            frame_rate_denominator,
            target_bitrate_bps,
            keyframe_interval,
            acceleration,
        })
    }

    pub fn with_input_pixel_format(mut self, pixel_format: PixelFormat) -> Self {
        self.input_pixel_format = Some(pixel_format);
        self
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

/// Immutable, retained platform payload for encoded packets.
///
/// Implementations keep every segment stable while the resource is alive.
/// This mirrors GStreamer's ref-counted `GstBuffer`/`GstMemory` ownership: a
/// packet may carry multiple native memory blocks through queues without
/// flattening them into a new byte vector.
pub trait NativeEncodedPacketPayload: Any + Send + Sync {
    fn byte_len(&self) -> usize;
    fn segment_count(&self) -> usize;
    fn segment(&self, index: usize) -> Option<&[u8]>;
    fn as_any(&self) -> &dyn Any;
}

#[derive(Clone)]
enum EncodedPacketPayload {
    /// Reference-counted so cloning a packet for multiple consumers does not
    /// duplicate the bitstream allocation.
    Cpu(Arc<Vec<u8>>),
    Native(Arc<dyn NativeEncodedPacketPayload>),
}

#[derive(Clone)]
pub struct EncodedVideoPacket {
    pub metadata: EncodedVideoPacketMetadata,
    payload: EncodedPacketPayload,
}

impl EncodedVideoPacket {
    pub fn new(
        metadata: EncodedVideoPacketMetadata,
        data: Vec<u8>,
    ) -> Result<Self, EncodedVideoPacketError> {
        if data.is_empty() {
            return Err(EncodedVideoPacketError::EmptyPayload);
        }
        Ok(Self {
            metadata,
            payload: EncodedPacketPayload::Cpu(Arc::new(data)),
        })
    }

    pub fn from_native(
        metadata: EncodedVideoPacketMetadata,
        payload: Arc<dyn NativeEncodedPacketPayload>,
    ) -> Result<Self, EncodedVideoPacketError> {
        let byte_len = payload.byte_len();
        let segment_count = payload.segment_count();
        if byte_len == 0 || segment_count == 0 {
            return Err(EncodedVideoPacketError::EmptyPayload);
        }
        let mut observed_len = 0_usize;
        for index in 0..segment_count {
            let segment = payload
                .segment(index)
                .ok_or(EncodedVideoPacketError::InvalidSegmentLayout)?;
            if segment.is_empty() {
                return Err(EncodedVideoPacketError::InvalidSegmentLayout);
            }
            observed_len = observed_len
                .checked_add(segment.len())
                .ok_or(EncodedVideoPacketError::InvalidSegmentLayout)?;
        }
        if observed_len != byte_len {
            return Err(EncodedVideoPacketError::InvalidSegmentLayout);
        }
        Ok(Self {
            metadata,
            payload: EncodedPacketPayload::Native(payload),
        })
    }

    /// Returns the packet bytes when they occupy one contiguous segment.
    /// Multi-segment packets remain zero-copy through [`Self::segments`].
    pub fn data(&self) -> Option<&[u8]> {
        match &self.payload {
            EncodedPacketPayload::Cpu(bytes) => Some(bytes.as_slice()),
            EncodedPacketPayload::Native(payload) if payload.segment_count() == 1 => {
                payload.segment(0)
            }
            EncodedPacketPayload::Native(_) => None,
        }
    }

    /// Iterates over borrowed packet memory blocks without merging or copying
    /// them. This is the preferred API for transports that support scatter/gather.
    pub fn segments(&self) -> impl Iterator<Item = &[u8]> + '_ {
        (0..self.segment_count()).filter_map(|index| match &self.payload {
            EncodedPacketPayload::Cpu(bytes) => (index == 0).then_some(bytes.as_slice()),
            EncodedPacketPayload::Native(payload) => payload.segment(index),
        })
    }

    pub fn segment_count(&self) -> usize {
        match &self.payload {
            EncodedPacketPayload::Cpu(_) => 1,
            EncodedPacketPayload::Native(payload) => payload.segment_count(),
        }
    }

    pub fn payload_len(&self) -> usize {
        match &self.payload {
            EncodedPacketPayload::Cpu(bytes) => bytes.len(),
            EncodedPacketPayload::Native(payload) => payload.byte_len(),
        }
    }

    pub fn native_payload(&self) -> Option<&dyn NativeEncodedPacketPayload> {
        match &self.payload {
            EncodedPacketPayload::Cpu(_) => None,
            EncodedPacketPayload::Native(payload) => Some(payload.as_ref()),
        }
    }
}

impl std::fmt::Debug for EncodedVideoPacket {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EncodedVideoPacket")
            .field("metadata", &self.metadata)
            .field("payload_len", &self.payload_len())
            .field(
                "native_payload",
                &matches!(self.payload, EncodedPacketPayload::Native(_)),
            )
            .finish()
    }
}

impl PartialEq for EncodedVideoPacket {
    fn eq(&self, other: &Self) -> bool {
        if self.metadata != other.metadata || self.payload_len() != other.payload_len() {
            return false;
        }
        let mut left_segments = self.segments();
        let mut right_segments = other.segments();
        let mut left = left_segments.next();
        let mut right = right_segments.next();
        let mut left_offset = 0;
        let mut right_offset = 0;
        loop {
            match (left, right) {
                (None, None) => return true,
                (Some(_), None) | (None, Some(_)) => return false,
                (Some(left_segment), Some(right_segment)) => {
                    let remaining_left = &left_segment[left_offset..];
                    let remaining_right = &right_segment[right_offset..];
                    let compared_len = remaining_left.len().min(remaining_right.len());
                    if remaining_left[..compared_len] != remaining_right[..compared_len] {
                        return false;
                    }
                    left_offset += compared_len;
                    right_offset += compared_len;
                    if left_offset == left_segment.len() {
                        left = left_segments.next();
                        left_offset = 0;
                    }
                    if right_offset == right_segment.len() {
                        right = right_segments.next();
                        right_offset = 0;
                    }
                }
            }
        }
    }
}

impl Eq for EncodedVideoPacket {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodedVideoPacketError {
    EmptyPayload,
    InvalidSegmentLayout,
}

impl std::fmt::Display for EncodedVideoPacketError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyPayload => formatter.write_str("encoded video packet payload is empty"),
            Self::InvalidSegmentLayout => {
                formatter.write_str("encoded video packet has an invalid segment layout")
            }
        }
    }
}

impl std::error::Error for EncodedVideoPacketError {}

/// A retained platform-owned set of codec headers.
///
/// The backing media object must stay alive and keep every returned slice
/// stable for the lifetime of this owner. This lets native encoders publish
/// configuration without copying small parameter-set payloads into Rust
/// vectors.
pub trait NativeEncodedVideoParameterSets: Send + Sync {
    fn parameter_set_count(&self) -> usize;
    fn parameter_set(&self, index: usize) -> Option<&[u8]>;
    fn as_any(&self) -> &dyn Any;
}

#[derive(Clone)]
enum EncodedVideoParameterSets {
    Owned(Arc<Vec<Vec<u8>>>),
    Native(Arc<dyn NativeEncodedVideoParameterSets>),
}

/// Codec initialization data required to decode length-prefixed AVC/HEVC
/// samples. Parameter sets may be owned by a native format description or by
/// the architecture-neutral byte representation used by synthetic callers.
pub struct EncodedVideoStreamConfig {
    codec: VideoCodec,
    width: u32,
    height: u32,
    /// Number of bytes used to prefix each NAL unit in encoded samples.
    nal_unit_length_bytes: u8,
    parameter_sets: EncodedVideoParameterSets,
}

impl EncodedVideoStreamConfig {
    pub fn new(
        codec: VideoCodec,
        width: u32,
        height: u32,
        nal_unit_length_bytes: u8,
        parameter_sets: Vec<Vec<u8>>,
    ) -> Result<Self, EncodedVideoStreamConfigError> {
        validate_encoded_video_stream_config(
            codec,
            width,
            height,
            nal_unit_length_bytes,
            parameter_sets.iter().map(Vec::as_slice),
        )?;

        Ok(Self {
            codec,
            width,
            height,
            nal_unit_length_bytes,
            parameter_sets: EncodedVideoParameterSets::Owned(Arc::new(parameter_sets)),
        })
    }

    /// Retain native codec headers without flattening or copying them.
    pub fn from_native(
        codec: VideoCodec,
        width: u32,
        height: u32,
        nal_unit_length_bytes: u8,
        parameter_sets: Arc<dyn NativeEncodedVideoParameterSets>,
    ) -> Result<Self, EncodedVideoStreamConfigError> {
        let count = parameter_sets.parameter_set_count();
        validate_encoded_video_stream_config(
            codec,
            width,
            height,
            nal_unit_length_bytes,
            (0..count).map(|index| parameter_sets.parameter_set(index).unwrap_or(&[])),
        )?;

        Ok(Self {
            codec,
            width,
            height,
            nal_unit_length_bytes,
            parameter_sets: EncodedVideoParameterSets::Native(parameter_sets),
        })
    }

    pub fn parameter_set_count(&self) -> usize {
        match &self.parameter_sets {
            EncodedVideoParameterSets::Owned(sets) => sets.len(),
            EncodedVideoParameterSets::Native(sets) => sets.parameter_set_count(),
        }
    }

    pub fn parameter_set(&self, index: usize) -> Option<&[u8]> {
        match &self.parameter_sets {
            EncodedVideoParameterSets::Owned(sets) => sets.get(index).map(std::vec::Vec::as_slice),
            EncodedVideoParameterSets::Native(sets) => sets.parameter_set(index),
        }
    }

    /// Return the retained native owner for platform adapters that can reuse
    /// a native codec description without rebuilding it from parameter sets.
    pub fn native_parameter_sets_owner(&self) -> Option<&dyn NativeEncodedVideoParameterSets> {
        match &self.parameter_sets {
            EncodedVideoParameterSets::Owned(_) => None,
            EncodedVideoParameterSets::Native(sets) => Some(sets.as_ref()),
        }
    }

    pub fn parameter_sets(&self) -> impl ExactSizeIterator<Item = &[u8]> + '_ {
        (0..self.parameter_set_count()).map(|index| {
            self.parameter_set(index)
                .expect("validated codec parameter set remains available")
        })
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

fn validate_encoded_video_stream_config<'a>(
    codec: VideoCodec,
    width: u32,
    height: u32,
    nal_unit_length_bytes: u8,
    parameter_sets: impl Iterator<Item = &'a [u8]>,
) -> Result<(), EncodedVideoStreamConfigError> {
    if width == 0 || height == 0 {
        return Err(EncodedVideoStreamConfigError::ZeroDimensions);
    }
    if !(1..=4).contains(&nal_unit_length_bytes) {
        return Err(EncodedVideoStreamConfigError::InvalidNalLengthField);
    }

    let mut count = 0_usize;
    let mut has_sequence = false;
    let mut has_picture = false;
    let mut has_video_parameter = false;
    for parameter_set in parameter_sets {
        if parameter_set.is_empty() {
            return Err(EncodedVideoStreamConfigError::MissingParameterSets);
        }
        if parameter_set.len() > 1024 * 1024 {
            return Err(EncodedVideoStreamConfigError::ParameterSetTooLarge);
        }
        count = count.saturating_add(1);
        let Some(header) = parameter_set.first() else {
            return Err(EncodedVideoStreamConfigError::MissingParameterSets);
        };
        match codec {
            VideoCodec::H264 => match header & 0x1f {
                7 => has_sequence = true,
                8 => has_picture = true,
                _ => {}
            },
            VideoCodec::Hevc => match (header >> 1) & 0x3f {
                32 => has_video_parameter = true,
                33 => has_sequence = true,
                34 => has_picture = true,
                _ => {}
            },
        }
    }
    if count == 0 {
        return Err(EncodedVideoStreamConfigError::MissingParameterSets);
    }
    let complete = match codec {
        VideoCodec::H264 => has_sequence && has_picture,
        VideoCodec::Hevc => has_video_parameter && has_sequence && has_picture,
    };
    if !complete {
        return Err(EncodedVideoStreamConfigError::IncompleteParameterSets);
    }
    Ok(())
}

impl Clone for EncodedVideoStreamConfig {
    fn clone(&self) -> Self {
        Self {
            codec: self.codec,
            width: self.width,
            height: self.height,
            nal_unit_length_bytes: self.nal_unit_length_bytes,
            parameter_sets: self.parameter_sets.clone(),
        }
    }
}

impl std::fmt::Debug for EncodedVideoStreamConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EncodedVideoStreamConfig")
            .field("codec", &self.codec)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("nal_unit_length_bytes", &self.nal_unit_length_bytes)
            .field("parameter_set_count", &self.parameter_set_count())
            .finish()
    }
}

impl PartialEq for EncodedVideoStreamConfig {
    fn eq(&self, other: &Self) -> bool {
        self.codec == other.codec
            && self.width == other.width
            && self.height == other.height
            && self.nal_unit_length_bytes == other.nal_unit_length_bytes
            && self.parameter_sets().eq(other.parameter_sets())
    }
}

impl Eq for EncodedVideoStreamConfig {}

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
        let payload_len = packet.payload_len();
        if payload_len > self.max_packet_bytes {
            self.oversized.fetch_add(1, Ordering::Relaxed);
            return Err(EncodedVideoPacketQueuePushError {
                kind: EncodedVideoPacketQueuePushErrorKind::PacketTooLarge {
                    actual: payload_len,
                    maximum: self.max_packet_bytes,
                },
                packet,
            });
        }
        let bytes = payload_len as u64;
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
