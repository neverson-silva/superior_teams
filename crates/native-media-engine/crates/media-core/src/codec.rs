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
    /// Build an H.264 decoder configuration from its SPS/PPS NAL units.
    ///
    /// Remote streams carry their dimensions in the sequence parameter set,
    /// so callers do not need a separate, potentially stale width/height
    /// signal before opening a native decoder.
    pub fn from_h264_parameter_sets(
        nal_unit_length_bytes: u8,
        parameter_sets: Vec<Vec<u8>>,
    ) -> Result<Self, EncodedVideoStreamConfigError> {
        let (width, height) = parameter_sets
            .iter()
            .filter(|unit| unit.first().is_some_and(|header| header & 0x1f == 7))
            .find_map(|unit| h264_sps_dimensions(unit))
            .ok_or(EncodedVideoStreamConfigError::InvalidH264SequenceParameterSet)?;
        Self::new(
            VideoCodec::H264,
            width,
            height,
            nal_unit_length_bytes,
            parameter_sets,
        )
    }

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
    InvalidH264SequenceParameterSet,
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
            Self::InvalidH264SequenceParameterSet => {
                formatter.write_str("H.264 sequence parameter set has invalid dimensions")
            }
        }
    }
}

impl std::error::Error for EncodedVideoStreamConfigError {}

fn h264_sps_dimensions(sps: &[u8]) -> Option<(u32, u32)> {
    if sps.len() < 4 || sps[0] & 0x1f != 7 {
        return None;
    }
    let mut rbsp = Vec::with_capacity(sps.len().saturating_sub(1));
    let mut zeroes = 0_u8;
    for byte in &sps[1..] {
        if zeroes >= 2 && *byte == 3 {
            zeroes = 0;
            continue;
        }
        rbsp.push(*byte);
        zeroes = if *byte == 0 {
            zeroes.saturating_add(1)
        } else {
            0
        };
    }
    let mut bits = H264BitReader::new(&rbsp);
    let profile_idc = bits.read_bits(8)?;
    bits.skip_bits(16)?; // constraint flags and level_idc
    bits.read_ue()?; // seq_parameter_set_id

    let mut chroma_format_idc = 1_u32;
    let mut separate_colour_plane = false;
    if matches!(
        profile_idc,
        44 | 83 | 86 | 100 | 110 | 118 | 122 | 128 | 134 | 135 | 138 | 139 | 144 | 244
    ) {
        chroma_format_idc = bits.read_ue()?;
        if chroma_format_idc > 3 {
            return None;
        }
        if chroma_format_idc == 3 {
            separate_colour_plane = bits.read_bit()?;
        }
        bits.read_ue()?; // bit_depth_luma_minus8
        bits.read_ue()?; // bit_depth_chroma_minus8
        bits.skip_bits(1)?; // qpprime_y_zero_transform_bypass_flag
        if bits.read_bit()? {
            let scaling_list_count = if chroma_format_idc == 3 { 12 } else { 8 };
            for index in 0..scaling_list_count {
                if bits.read_bit()? {
                    skip_h264_scaling_list(&mut bits, if index < 6 { 16 } else { 64 })?;
                }
            }
        }
    }

    bits.read_ue()?; // log2_max_frame_num_minus4
    match bits.read_ue()? {
        0 => {
            bits.read_ue()?; // log2_max_pic_order_cnt_lsb_minus4
        }
        1 => {
            bits.skip_bits(1)?; // delta_pic_order_always_zero_flag
            bits.read_se()?;
            bits.read_se()?;
            let cycle = bits.read_ue()?;
            if cycle > 255 {
                return None;
            }
            for _ in 0..cycle {
                bits.read_se()?;
            }
        }
        2 => {}
        _ => return None,
    }
    bits.read_ue()?; // max_num_ref_frames
    bits.skip_bits(1)?; // gaps_in_frame_num_value_allowed_flag
    let width_in_mbs = bits.read_ue()?.checked_add(1)?;
    let height_in_map_units = bits.read_ue()?.checked_add(1)?;
    let frame_mbs_only = bits.read_bit()?;
    if !frame_mbs_only {
        bits.skip_bits(1)?; // mb_adaptive_frame_field_flag
    }
    bits.skip_bits(1)?; // direct_8x8_inference_flag
    let (crop_left, crop_right, crop_top, crop_bottom) = if bits.read_bit()? {
        (
            bits.read_ue()?,
            bits.read_ue()?,
            bits.read_ue()?,
            bits.read_ue()?,
        )
    } else {
        (0, 0, 0, 0)
    };

    let chroma_array_type = if separate_colour_plane {
        0
    } else {
        chroma_format_idc
    };
    let (sub_width_c, sub_height_c) = match chroma_array_type {
        0 => (1_u32, 1_u32),
        1 => (2, 2),
        2 => (2, 1),
        3 => (1, 1),
        _ => return None,
    };
    let crop_unit_x = if chroma_array_type == 0 {
        1
    } else {
        sub_width_c
    };
    let crop_unit_y = if chroma_array_type == 0 {
        2 - u32::from(frame_mbs_only)
    } else {
        sub_height_c * (2 - u32::from(frame_mbs_only))
    };
    let coded_width = width_in_mbs.checked_mul(16)?;
    let coded_height = height_in_map_units
        .checked_mul(16)?
        .checked_mul(2 - u32::from(frame_mbs_only))?;
    let crop_width = crop_left
        .checked_add(crop_right)?
        .checked_mul(crop_unit_x)?;
    let crop_height = crop_top
        .checked_add(crop_bottom)?
        .checked_mul(crop_unit_y)?;
    let width = coded_width.checked_sub(crop_width)?;
    let height = coded_height.checked_sub(crop_height)?;
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

fn skip_h264_scaling_list(bits: &mut H264BitReader<'_>, size: usize) -> Option<()> {
    let mut last_scale = 8_i32;
    let mut next_scale = 8_i32;
    for _ in 0..size {
        if next_scale != 0 {
            let delta_scale = bits.read_se()?;
            next_scale = (last_scale + delta_scale + 256).rem_euclid(256);
        }
        if next_scale != 0 {
            last_scale = next_scale;
        }
    }
    Some(())
}

struct H264BitReader<'a> {
    bytes: &'a [u8],
    bit_index: usize,
}

impl<'a> H264BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            bit_index: 0,
        }
    }

    fn read_bit(&mut self) -> Option<bool> {
        let byte = *self.bytes.get(self.bit_index / 8)?;
        let bit = (byte >> (7 - self.bit_index % 8)) & 1 != 0;
        self.bit_index = self.bit_index.checked_add(1)?;
        Some(bit)
    }

    fn read_bits(&mut self, count: u8) -> Option<u32> {
        let mut value = 0_u32;
        for _ in 0..count {
            value = (value << 1) | u32::from(self.read_bit()?);
        }
        Some(value)
    }

    fn skip_bits(&mut self, count: usize) -> Option<()> {
        for _ in 0..count {
            self.read_bit()?;
        }
        Some(())
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut leading_zeroes = 0_u8;
        while !self.read_bit()? {
            leading_zeroes = leading_zeroes.checked_add(1)?;
            if leading_zeroes > 31 {
                return None;
            }
        }
        let suffix = self.read_bits(leading_zeroes)?;
        ((1_u32 << leading_zeroes) - 1).checked_add(suffix)
    }

    fn read_se(&mut self) -> Option<i32> {
        let code = self.read_ue()?;
        let magnitude = i32::try_from(code.checked_add(1)? / 2).ok()?;
        Some(if code & 1 == 0 { -magnitude } else { magnitude })
    }
}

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
