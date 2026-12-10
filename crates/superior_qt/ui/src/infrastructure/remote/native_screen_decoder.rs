//! Hardware-preferred H.264 decoder for remote screen-share tracks.
//!
//! RTC owns RTP depacketization; this adapter passes complete access units to
//! the existing native media engine and normalizes decoded output to I420 for
//! Qt's QVideoSink bridge. The caller keeps OpenH264 as the software fallback.

use std::sync::Arc;

use superiorteams_media_core::codec::{
    EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoStreamConfig,
    HardwareAccelerationPolicy, VideoCodec,
};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use superiorteams_media_core::frame::{PixelFormat, VideoFrame};

#[derive(Debug)]
pub struct DecodedI420Frame {
    pub width: u32,
    pub height: u32,
    pub planes: Vec<u8>,
    pub timestamp_ms: u64,
}

pub struct NativeScreenDecoder {
    backend: PlatformDecoder,
    packet_sequence: u64,
}

impl NativeScreenDecoder {
    pub fn open(width: u32, height: u32, parameter_sets: Vec<Vec<u8>>) -> Result<Self, String> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err("H.264 screen-share dimensions must be non-zero and even".into());
        }
        let stream = Arc::new(
            EncodedVideoStreamConfig::new(VideoCodec::H264, width, height, 4, parameter_sets)
                .map_err(|error| error.to_string())?,
        );
        let backend = PlatformDecoder::open(stream)?;
        Ok(Self {
            backend,
            packet_sequence: 0,
        })
    }

    /// Submit one Annex-B access unit and return every decoded frame currently
    /// available. RTP's 90 kHz clock is converted to a monotonic nanosecond
    /// timeline by the caller before it reaches this boundary.
    pub fn decode(
        &mut self,
        annex_b: &[u8],
        timestamp_ns: u64,
    ) -> Result<Vec<DecodedI420Frame>, String> {
        self.packet_sequence = self.packet_sequence.saturating_add(1);
        let avcc = annex_b_to_length_prefixed(annex_b)?;
        let packet = EncodedVideoPacket::new(
            EncodedVideoPacketMetadata {
                sequence: self.packet_sequence,
                timestamp_ns,
                duration_ns: 0,
                keyframe: None,
            },
            avcc,
        )
        .map_err(|error| error.to_string())?;
        self.backend.decode(&packet, annex_b, timestamp_ns)
    }
}

fn annex_b_to_length_prefixed(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let nals = annex_b_nals(bytes)?;
    let mut output = Vec::with_capacity(bytes.len().saturating_add(nals.len() * 4));
    for nal in nals {
        let length = u32::try_from(nal.len()).map_err(|_| "H.264 NAL unit exceeds 4 GiB")?;
        output.extend_from_slice(&length.to_be_bytes());
        output.extend_from_slice(nal);
    }
    Ok(output)
}

pub fn parameter_sets_from_annex_b(bytes: &[u8]) -> Vec<Vec<u8>> {
    annex_b_nals(bytes)
        .unwrap_or_default()
        .into_iter()
        .filter(|nal| nal.first().is_some_and(|byte| matches!(byte & 0x1f, 7 | 8)))
        .map(<[u8]>::to_vec)
        .collect()
}

fn annex_b_nals(bytes: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut starts = Vec::new();
    let mut index = 0;
    while index + 3 <= bytes.len() {
        let prefix = if bytes[index..].starts_with(&[0, 0, 0, 1]) {
            Some(4)
        } else if bytes[index..].starts_with(&[0, 0, 1]) {
            Some(3)
        } else {
            None
        };
        if let Some(prefix) = prefix {
            starts.push((index, index + prefix));
            index += prefix;
        } else {
            index += 1;
        }
    }
    if starts.is_empty() {
        return Err("H.264 access unit is not Annex-B".into());
    }
    let mut nals = Vec::with_capacity(starts.len());
    for (ordinal, (_, nal_start)) in starts.iter().copied().enumerate() {
        let mut nal_end = starts
            .get(ordinal + 1)
            .map_or(bytes.len(), |(next_start, _)| *next_start);
        while nal_end > nal_start && bytes[nal_end - 1] == 0 {
            nal_end -= 1;
        }
        if nal_end > nal_start {
            nals.push(&bytes[nal_start..nal_end]);
        }
    }
    if nals.is_empty() {
        return Err("H.264 access unit contains no NAL units".into());
    }
    Ok(nals)
}

#[cfg(target_os = "macos")]
struct PlatformDecoder {
    decoder: superiorteams_media_platform::MacVideoDecoder,
    adapter: superiorteams_media_platform::NativePlatformAdapters,
}

#[cfg(target_os = "linux")]
struct PlatformDecoder {
    decoder: superiorteams_media_platform::LinuxVideoDecoder,
}

#[cfg(target_os = "windows")]
struct PlatformDecoder {
    decoder: superiorteams_media_platform::MediaFoundationCodecSession,
}

#[cfg(target_os = "macos")]
impl PlatformDecoder {
    fn open(stream: Arc<EncodedVideoStreamConfig>) -> Result<Self, String> {
        use superiorteams_media_application::ports::video_codec::VideoDecoderPort;
        let adapter = superiorteams_media_platform::NativePlatformAdapters;
        let decoder = adapter
            .open_video_decoder(superiorteams_media_platform::MacVideoDecoderRequest {
                stream_config: stream,
                acceleration: HardwareAccelerationPolicy::PreferHardware,
                frame_queue_capacity: 2,
                output_pixel_format: Some(
                    superiorteams_media_platform::MacVideoDecoderOutputPixelFormat::Nv12VideoRange,
                ),
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { decoder, adapter })
    }

    fn decode(
        &mut self,
        packet: &EncodedVideoPacket,
        _: &[u8],
        timestamp_ns: u64,
    ) -> Result<Vec<DecodedI420Frame>, String> {
        use superiorteams_media_application::ports::{
            video_codec::VideoDecoderSessionPort, video_io::VideoIoPort,
        };
        self.decoder
            .submit_encoded_packet(packet)
            .map_err(|error| error.to_string())?;
        let mut frames = Vec::new();
        while let Some(frame) = self.decoder.try_next_decoded_frame() {
            let preview = self
                .adapter
                .copy_for_preview(&frame)
                .map_err(|error| error.to_string())?;
            if preview.format != superiorteams_media_application::VideoPreviewPixelFormat::I420 {
                return Err("VideoToolbox returned a non-I420 preview frame".into());
            }
            frames.push(DecodedI420Frame {
                width: preview.width,
                height: preview.height,
                planes: preview.pixels,
                timestamp_ms: timestamp_ns / 1_000_000,
            });
        }
        Ok(frames)
    }
}

#[cfg(target_os = "linux")]
impl PlatformDecoder {
    fn open(stream: Arc<EncodedVideoStreamConfig>) -> Result<Self, String> {
        use superiorteams_media_application::ports::video_codec::VideoDecoderPort;
        let decoder = superiorteams_media_platform::NativePlatformAdapters
            .open_video_decoder(superiorteams_media_platform::LinuxVideoDecoderRequest {
                stream_config: stream,
                acceleration: HardwareAccelerationPolicy::PreferHardware,
                frame_queue_capacity: 2,
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { decoder })
    }

    fn decode(
        &mut self,
        packet: &EncodedVideoPacket,
        _: &[u8],
        timestamp_ns: u64,
    ) -> Result<Vec<DecodedI420Frame>, String> {
        use superiorteams_media_application::ports::video_codec::VideoDecoderSessionPort;
        self.decoder
            .submit_encoded_packet(packet)
            .map_err(|error| error.to_string())?;
        let mut frames = Vec::new();
        while let Some(frame) = self.decoder.try_next_decoded_frame() {
            frames.push(nv12_frame_to_i420(&frame, timestamp_ns)?);
        }
        Ok(frames)
    }
}

#[cfg(target_os = "windows")]
impl PlatformDecoder {
    fn open(stream: Arc<EncodedVideoStreamConfig>) -> Result<Self, String> {
        use superiorteams_media_platform::{
            MediaFoundationCodecConfig, MediaFoundationCodecDirection, MediaFoundationCodecPolicy,
            MediaFoundationCodecType,
        };
        let mut config = MediaFoundationCodecConfig::new(
            MediaFoundationCodecType::H264,
            MediaFoundationCodecDirection::Decode,
            stream.width(),
            stream.height(),
        );
        config.policy = MediaFoundationCodecPolicy::PreferHardware;
        config.output_queue_capacity = 2;
        let decoder =
            superiorteams_media_platform::MediaFoundationCodecSession::start(config, None)
                .map_err(|error| error.to_string())?;
        Ok(Self { decoder })
    }

    fn decode(
        &mut self,
        _: &EncodedVideoPacket,
        annex_b: &[u8],
        timestamp_ns: u64,
    ) -> Result<Vec<DecodedI420Frame>, String> {
        use superiorteams_media_platform::{
            MediaFoundationCodecOutput, MediaFoundationEncodedPacket,
        };
        let timestamp_100ns = i64::try_from(timestamp_ns / 100).ok();
        let packet = MediaFoundationEncodedPacket {
            data: Arc::from(annex_b.to_vec()),
            timestamp_100ns,
            duration_100ns: Some(333_333),
            key_frame: None,
        };
        self.decoder
            .submit_encoded_packet(&packet)
            .map_err(|error| error.to_string())?;
        let mut frames = Vec::new();
        while let Some(output) = self
            .decoder
            .try_next_output()
            .map_err(|error| error.to_string())?
        {
            if let MediaFoundationCodecOutput::Decoded(frame) = output {
                frames.push(nv12_frame_to_i420(&frame, timestamp_ns)?);
            }
        }
        Ok(frames)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn nv12_frame_to_i420(frame: &VideoFrame, timestamp_ns: u64) -> Result<DecodedI420Frame, String> {
    let format = &frame.metadata().format;
    if format.pixel_format != PixelFormat::Nv12 || format.width % 2 != 0 || format.height % 2 != 0 {
        return Err("native H.264 decoder did not return even-dimension NV12".into());
    }
    let pixels = frame.cpu_bytes().ok_or_else(|| {
        "native decoder returned a GPU frame without a CPU preview mapping".to_owned()
    })?;
    let y_plane = format
        .planes
        .first()
        .ok_or("NV12 frame has no luma plane")?;
    let uv_plane = format
        .planes
        .get(1)
        .ok_or("NV12 frame has no chroma plane")?;
    let y_offset = y_plane.offset.ok_or("NV12 luma plane offset is missing")?;
    let uv_offset = uv_plane
        .offset
        .ok_or("NV12 chroma plane offset is missing")?;
    let width = format.width as usize;
    let height = format.height as usize;
    let chroma_width = width / 2;
    let chroma_height = height / 2;
    let mut output = Vec::with_capacity(width * height * 3 / 2);
    for row in 0..height {
        let start = y_offset + row * y_plane.row_stride;
        output.extend_from_slice(
            pixels
                .get(start..start + width)
                .ok_or("NV12 luma plane exceeds its frame buffer")?,
        );
    }
    let chroma_size = chroma_width * chroma_height;
    let mut u_plane = Vec::with_capacity(chroma_size);
    let mut v_plane = Vec::with_capacity(chroma_size);
    for row in 0..chroma_height {
        let start = uv_offset + row * uv_plane.row_stride;
        let line = pixels
            .get(start..start + width)
            .ok_or("NV12 chroma plane exceeds its frame buffer")?;
        for pair in line.chunks_exact(2) {
            u_plane.push(pair[0]);
            v_plane.push(pair[1]);
        }
    }
    output.extend_from_slice(&u_plane);
    output.extend_from_slice(&v_plane);
    Ok(DecodedI420Frame {
        width: format.width,
        height: format.height,
        planes: output,
        timestamp_ms: timestamp_ns / 1_000_000,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
struct PlatformDecoder;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
impl PlatformDecoder {
    fn open(_: Arc<EncodedVideoStreamConfig>) -> Result<Self, String> {
        Err("native H.264 screen-share decoding is unavailable on this platform".into())
    }

    fn decode(
        &mut self,
        _: &EncodedVideoPacket,
        _: &[u8],
        _: u64,
    ) -> Result<Vec<DecodedI420Frame>, String> {
        Err("native H.264 screen-share decoding is unavailable on this platform".into())
    }
}
