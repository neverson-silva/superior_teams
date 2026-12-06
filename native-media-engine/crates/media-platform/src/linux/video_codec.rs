//! Linux H.264 codec selection with FFmpeg-backed NVENC/VA-API/NVDEC sessions
//! and explicit OpenH264 software fallback. Pipe uploads and NV12 readback are
//! counted; neither process path is treated as zero-copy.

use std::sync::{Arc, Mutex, atomic::Ordering};

use crossbeam_queue::ArrayQueue;
use openh264::{
    OpenH264API,
    decoder::Decoder,
    encoder::{BitRate, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, Profile},
    formats::{YUVSlices, YUVSource},
};
use superiorteams_media_application::ports::video_codec::{
    VideoDecoderPort, VideoDecoderSessionPort, VideoEncoderPort, VideoEncoderSessionPort,
};
use superiorteams_media_core::{
    codec::{
        EncodedVideoPacket, EncodedVideoPacketMetadata, EncodedVideoPacketQueue,
        EncodedVideoStreamConfig, HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile,
        VideoEncoderConfig,
    },
    frame::{
        Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
    },
};

use super::ffmpeg_h264::{
    FfmpegH264Decoder, FfmpegH264Encoder, H264HardwareDecoderDevice, H264HardwareDecoderMetrics,
    H264HardwareEncoderDevice, H264HardwareEncoderMetrics, probe_h264_hardware_decoder,
    probe_h264_hardware_encoder,
};
use super::{
    LinuxPipeWireNativeVideoFrame, LinuxPortalNativeVideoFrame, LinuxV4l2NativeVideoFrame,
    LinuxVulkanDmaBufVideoFrame,
};
use crate::linux_model::should_fallback_h264_before_output;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinuxVideoCodecBackend {
    OpenH264Software,
    FfmpegNvenc,
    FfmpegQsv,
    FfmpegVaapi,
    FfmpegVulkanVideo,
    FfmpegNvdec,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxVideoCodecMetrics {
    pub backend: LinuxVideoCodecBackend,
    /// Why a preferred native path fell back to OpenH264. `SoftwareOnly`
    /// sessions leave this unset.
    pub hardware_fallback_reason: Option<String>,
    pub frames_submitted: u64,
    pub frames_output: u64,
    pub frames_dropped: u64,
    /// Software frames accepted by OpenH264 but skipped by its rate controller.
    pub frames_skipped: u64,
    /// Bytes read from CPU storage or a retained native mapped capture buffer.
    pub source_bytes_read: u64,
    /// GPU-to-CPU bytes materialized only when the selected encoder cannot
    /// consume the Vulkan DMA-BUF surface directly.
    pub gpu_readback_bytes: u64,
    /// I420 bytes written during software pixel conversion.
    pub conversion_bytes_written: u64,
    /// Annex-B bytes copied into the engine's length-prefixed packet storage.
    pub encoded_packet_bytes_copied: u64,
    /// Raw NV12 bytes copied through the FFmpeg input pipe for hardware encode.
    pub hardware_input_bytes_written: u64,
    pub queue_capacity: usize,
    pub queued_packets: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinuxVideoDecoderMetrics {
    pub backend: LinuxVideoCodecBackend,
    pub hardware_fallback_reason: Option<String>,
    pub frames_output: u64,
    pub frames_dropped: u64,
    pub hardware_input_bytes_written: u64,
    pub hardware_output_bytes_copied: u64,
    pub queued_frames: usize,
}

#[derive(Clone, Debug)]
pub struct LinuxVideoEncoderRequest {
    pub config: VideoEncoderConfig,
    pub packet_queue_capacity: usize,
    pub max_packet_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct LinuxVideoDecoderRequest {
    pub stream_config: Arc<EncodedVideoStreamConfig>,
    pub acceleration: HardwareAccelerationPolicy,
    pub frame_queue_capacity: usize,
}

pub struct LinuxVideoEncoder {
    encoder: Option<Encoder>,
    hardware_encoder: Option<FfmpegH264Encoder>,
    hardware_metrics: Arc<H264HardwareEncoderMetrics>,
    backend: LinuxVideoCodecBackend,
    config: VideoEncoderConfig,
    hardware_fallback_reason: Option<String>,
    queue: Arc<EncodedVideoPacketQueue>,
    stream_config: Arc<Mutex<Option<Arc<EncodedVideoStreamConfig>>>>,
    frames_submitted: u64,
    frames_output: u64,
    frames_dropped: u64,
    frames_skipped: u64,
    source_bytes_read: u64,
    gpu_readback_bytes: u64,
    conversion_bytes_written: u64,
    encoded_packet_bytes_copied: u64,
    finished: bool,
}

pub struct LinuxVideoDecoder {
    decoder: Option<Decoder>,
    hardware_decoder: Option<FfmpegH264Decoder>,
    hardware_metrics: Arc<H264HardwareDecoderMetrics>,
    backend: LinuxVideoCodecBackend,
    stream_config: Arc<EncodedVideoStreamConfig>,
    hardware_fallback_reason: Option<String>,
    frames: Arc<ArrayQueue<VideoFrame>>,
    frames_output: u64,
    frames_dropped: u64,
    finished: bool,
}

#[derive(Debug)]
pub enum LinuxVideoEncoderError {
    UnsupportedCodec(VideoCodec),
    HardwareRequired(String),
    HardwareBackend(String),
    InvalidConfiguration(&'static str),
    OpenH264(String),
    UnsupportedPixelFormat(PixelFormat),
    InvalidFrame(String),
    InvalidBitstream(&'static str),
    PacketQueue(String),
    Packet(String),
    DecoderFinished,
    EncoderFinished,
}

impl std::fmt::Display for LinuxVideoEncoderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedCodec(codec) => {
                write!(f, "Linux software codec does not support {codec:?}")
            }
            Self::HardwareRequired(reason) => {
                write!(f, "hardware H.264 is required but unavailable: {reason}")
            }
            Self::HardwareBackend(error) => {
                write!(f, "Linux FFmpeg hardware codec failed: {error}")
            }
            Self::InvalidConfiguration(reason) => {
                write!(f, "invalid Linux video codec configuration: {reason}")
            }
            Self::OpenH264(error) => write!(f, "OpenH264 failed: {error}"),
            Self::UnsupportedPixelFormat(format) => write!(
                f,
                "OpenH264 software encoder does not support input format {format:?}"
            ),
            Self::InvalidFrame(error) => write!(f, "invalid video frame for OpenH264: {error}"),
            Self::InvalidBitstream(error) => write!(f, "invalid H.264 bitstream: {error}"),
            Self::PacketQueue(error) => write!(f, "encoded packet queue error: {error}"),
            Self::Packet(error) => write!(f, "encoded packet error: {error}"),
            Self::DecoderFinished => f.write_str("Linux video decoder has already finished"),
            Self::EncoderFinished => f.write_str("Linux video encoder has already finished"),
        }
    }
}

impl std::error::Error for LinuxVideoEncoderError {}

impl VideoEncoderPort for super::super::NativePlatformAdapters {
    type Request = LinuxVideoEncoderRequest;
    type Session = LinuxVideoEncoder;
    type Error = LinuxVideoEncoderError;

    fn open_video_encoder(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        let config = request.config;
        if config.codec != VideoCodec::H264 {
            return Err(LinuxVideoEncoderError::UnsupportedCodec(config.codec));
        }
        if config.width % 2 != 0 || config.height % 2 != 0 {
            return Err(LinuxVideoEncoderError::InvalidConfiguration(
                "OpenH264 I420 requires even width and height",
            ));
        }
        if request.packet_queue_capacity == 0 || request.max_packet_bytes == 0 {
            return Err(LinuxVideoEncoderError::InvalidConfiguration(
                "packet queue capacity and maximum packet size must be non-zero",
            ));
        }
        let encoder_config = openh264_encoder_config(config)?;
        let queue = Arc::new(
            EncodedVideoPacketQueue::new(request.packet_queue_capacity, request.max_packet_bytes)
                .map_err(|error| LinuxVideoEncoderError::PacketQueue(error.to_string()))?,
        );
        let stream_config = Arc::new(Mutex::new(None));
        let hardware_metrics = Arc::new(H264HardwareEncoderMetrics::default());
        let mut hardware_fallback_reason = None;
        if config.acceleration != HardwareAccelerationPolicy::SoftwareOnly {
            match probe_h264_hardware_encoder(config) {
                Ok(device) => {
                    let result = FfmpegH264Encoder::open(
                        &device,
                        config,
                        Arc::clone(&queue),
                        Arc::clone(&stream_config),
                        Arc::clone(&hardware_metrics),
                    );
                    match result {
                        Ok(hardware_encoder) => {
                            let backend = match device {
                                H264HardwareEncoderDevice::Nvenc { .. } => {
                                    LinuxVideoCodecBackend::FfmpegNvenc
                                }
                                H264HardwareEncoderDevice::Qsv { .. } => {
                                    LinuxVideoCodecBackend::FfmpegQsv
                                }
                                H264HardwareEncoderDevice::Vaapi { .. } => {
                                    LinuxVideoCodecBackend::FfmpegVaapi
                                }
                                H264HardwareEncoderDevice::VulkanVideo { .. } => {
                                    LinuxVideoCodecBackend::FfmpegVulkanVideo
                                }
                            };
                            return Ok(LinuxVideoEncoder {
                                encoder: None,
                                hardware_encoder: Some(hardware_encoder),
                                hardware_metrics,
                                backend,
                                config,
                                hardware_fallback_reason: None,
                                queue,
                                stream_config,
                                frames_submitted: 0,
                                frames_output: 0,
                                frames_dropped: 0,
                                frames_skipped: 0,
                                source_bytes_read: 0,
                                gpu_readback_bytes: 0,
                                conversion_bytes_written: 0,
                                encoded_packet_bytes_copied: 0,
                                finished: false,
                            });
                        }
                        Err(error) => {
                            if config.acceleration == HardwareAccelerationPolicy::RequireHardware {
                                return Err(LinuxVideoEncoderError::HardwareRequired(error));
                            }
                            hardware_fallback_reason = Some(format!(
                                "hardware encoder probe succeeded, but the FFmpeg session could not start: {error}"
                            ));
                        }
                    }
                }
                Err(reason) => {
                    if config.acceleration == HardwareAccelerationPolicy::RequireHardware {
                        return Err(LinuxVideoEncoderError::HardwareRequired(reason));
                    }
                    hardware_fallback_reason = Some(reason);
                }
            }
        }
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), encoder_config)
            .map_err(|error| LinuxVideoEncoderError::OpenH264(error.to_string()))?;
        Ok(LinuxVideoEncoder {
            encoder: Some(encoder),
            hardware_encoder: None,
            hardware_metrics,
            backend: LinuxVideoCodecBackend::OpenH264Software,
            config,
            hardware_fallback_reason,
            queue,
            stream_config,
            frames_submitted: 0,
            frames_output: 0,
            frames_dropped: 0,
            frames_skipped: 0,
            source_bytes_read: 0,
            gpu_readback_bytes: 0,
            conversion_bytes_written: 0,
            encoded_packet_bytes_copied: 0,
            finished: false,
        })
    }
}

impl LinuxVideoEncoder {
    pub fn backend(&self) -> LinuxVideoCodecBackend {
        self.backend
    }

    pub fn stream_config(&self) -> Option<Arc<EncodedVideoStreamConfig>> {
        self.stream_config
            .lock()
            .ok()
            .and_then(|stream| stream.as_ref().map(Arc::clone))
    }

    pub fn metrics(&self) -> LinuxVideoCodecMetrics {
        let queue = self.queue.metrics();
        LinuxVideoCodecMetrics {
            backend: self.backend(),
            hardware_fallback_reason: self.hardware_fallback_reason.clone(),
            frames_submitted: self.frames_submitted,
            frames_output: self
                .frames_output
                .saturating_add(self.hardware_metrics.frames_output.load(Ordering::Relaxed)),
            frames_dropped: self
                .frames_dropped
                .saturating_add(self.hardware_metrics.frames_dropped.load(Ordering::Relaxed)),
            frames_skipped: self.frames_skipped,
            source_bytes_read: self.source_bytes_read,
            gpu_readback_bytes: self.gpu_readback_bytes,
            conversion_bytes_written: self.conversion_bytes_written,
            encoded_packet_bytes_copied: self.encoded_packet_bytes_copied.saturating_add(
                self.hardware_metrics
                    .packet_bytes_copied
                    .load(Ordering::Relaxed),
            ),
            hardware_input_bytes_written: self
                .hardware_metrics
                .input_bytes_written
                .load(Ordering::Relaxed),
            queue_capacity: queue.capacity,
            queued_packets: queue.queued,
        }
    }

    fn encode(&mut self, frame: &VideoFrame) -> Result<(), LinuxVideoEncoderError> {
        if self.finished {
            return Err(LinuxVideoEncoderError::EncoderFinished);
        }
        let readback_frame = if let Some(resource) = frame.native_resource() {
            resource
                .as_any()
                .downcast_ref::<LinuxVulkanDmaBufVideoFrame>()
                .map(|native| {
                    if native.dma_buf_fd().is_none()
                        || frame.metadata().format.pixel_format != PixelFormat::Nv12
                    {
                        return Err(LinuxVideoEncoderError::InvalidFrame(
                            "Vulkan native frame has no NV12 DMA-BUF output".into(),
                        ));
                    }
                    let (native_width, native_height) = native.dimensions();
                    if native_width != frame.metadata().format.width
                        || native_height != frame.metadata().format.height
                    {
                        return Err(LinuxVideoEncoderError::InvalidFrame(
                            "Vulkan NV12 surface dimensions do not match frame metadata".into(),
                        ));
                    }
                    let bytes = native
                        .readback_nv12()
                        .map_err(LinuxVideoEncoderError::HardwareBackend)?;
                    self.gpu_readback_bytes =
                        self.gpu_readback_bytes.saturating_add(bytes.len() as u64);
                    VideoFrame::from_cpu(frame.metadata().clone(), Arc::from(bytes)).map_err(
                        |error| {
                            LinuxVideoEncoderError::InvalidFrame(format!(
                                "Vulkan NV12 readback produced invalid frame: {error}"
                            ))
                        },
                    )
                })
                .transpose()?
        } else {
            None
        };
        let frame = readback_frame.as_ref().unwrap_or(frame);
        let metadata = frame.metadata();
        let format = &metadata.format;
        if format.width != self.config.width || format.height != self.config.height {
            return Err(LinuxVideoEncoderError::InvalidFrame(format!(
                "frame is {}x{}, encoder is {}x{}",
                format.width, format.height, self.config.width, self.config.height
            )));
        }
        let view = frame_view(frame)?;
        let width = format.width as usize;
        let height = format.height as usize;
        if self.hardware_encoder.is_some() {
            let (nv12, bytes_read) = if format.pixel_format == PixelFormat::Nv12 {
                copy_to_tightly_packed_nv12(&view, width, height)?
            } else {
                let (i420, bytes_read) = convert_to_i420(format, &view)?;
                (i420_to_nv12(&i420, width, height)?, bytes_read)
            };
            let duration_ns = frame_duration_ns(self.config);
            let submit_result = self
                .hardware_encoder
                .as_mut()
                .expect("hardware encoder is present while its submission branch is active")
                .submit(
                    &nv12,
                    EncodedVideoPacketMetadata {
                        sequence: metadata.sequence,
                        timestamp_ns: metadata.timestamp_ns,
                        duration_ns,
                        keyframe: None,
                    },
                );
            if let Err(error) = submit_result {
                // Stop and join the FFmpeg output reader before inspecting the
                // queue/configuration. It may have been publishing a packet
                // concurrently with the failed input write.
                drop(self.hardware_encoder.take());
                let stream_config_is_unset = self
                    .stream_config
                    .lock()
                    .is_ok_and(|stream| stream.is_none());
                let can_fall_back_before_output = should_fallback_h264_before_output(
                    self.config.acceleration,
                    self.hardware_metrics.frames_output.load(Ordering::Relaxed),
                    self.queue.metrics().queued,
                    !stream_config_is_unset,
                );
                if !can_fall_back_before_output {
                    self.finished = true;
                    return Err(LinuxVideoEncoderError::HardwareBackend(error));
                }

                // A failed first hardware submission is recoverable only
                // before packets or codec configuration have escaped. Once a
                // stream is visible to the consumer, switching encoders could
                // silently mix incompatible H.264 parameter sets.
                self.hardware_fallback_reason = Some(format!(
                    "hardware encoder failed before producing output; switched to OpenH264: {error}"
                ));
                self.backend = LinuxVideoCodecBackend::OpenH264Software;
                self.frames_dropped = self.frames_dropped.saturating_add(self.frames_submitted);
                self.encoder = Some(
                    Encoder::with_api_config(
                        OpenH264API::from_source(),
                        openh264_encoder_config(self.config)?,
                    )
                    .map_err(|error| LinuxVideoEncoderError::OpenH264(error.to_string()))?,
                );
                return self.encode(frame);
            }
            self.source_bytes_read = self.source_bytes_read.saturating_add(bytes_read as u64);
            self.conversion_bytes_written = self
                .conversion_bytes_written
                .saturating_add(nv12.len() as u64);
            self.frames_submitted = self.frames_submitted.saturating_add(1);
            return Ok(());
        }

        let (i420, bytes_read) = convert_to_i420(format, &view)?;
        self.source_bytes_read = self.source_bytes_read.saturating_add(bytes_read as u64);
        self.conversion_bytes_written = self
            .conversion_bytes_written
            .saturating_add(i420.len() as u64);
        let luma_len = width * height;
        let chroma_len = luma_len / 4;
        let y = &i420[..luma_len];
        let u = &i420[luma_len..luma_len + chroma_len];
        let v = &i420[luma_len + chroma_len..];
        let source = YUVSlices::new((y, u, v), (width, height), (width, width / 2, width / 2));
        let encoder = self.encoder.as_mut().ok_or_else(|| {
            LinuxVideoEncoderError::OpenH264("software encoder is unavailable".into())
        })?;
        let bitstream = encoder
            .encode(&source)
            .map_err(|error| LinuxVideoEncoderError::OpenH264(error.to_string()))?;
        let frame_type = bitstream.frame_type();
        let mut annex_b = Vec::new();
        bitstream.write_vec(&mut annex_b);
        if annex_b.is_empty() {
            self.frames_submitted = self.frames_submitted.saturating_add(1);
            self.frames_skipped = self.frames_skipped.saturating_add(1);
            return Ok(());
        }
        let nals = split_annex_b(&annex_b)?;
        let mut parameter_sets = Vec::new();
        let mut packet_bytes = Vec::with_capacity(annex_b.len() + nals.len() * 4);
        for nal in &nals {
            if let Some(7 | 8) = nal.first().map(|byte| byte & 0x1f) {
                parameter_sets.push(nal.to_vec());
            }
            let nal_len = u32::try_from(nal.len())
                .map_err(|_| LinuxVideoEncoderError::InvalidBitstream("NAL unit is too large"))?;
            packet_bytes.extend_from_slice(&nal_len.to_be_bytes());
            packet_bytes.extend_from_slice(nal);
        }
        let has_stream_config = self
            .stream_config
            .lock()
            .is_ok_and(|stream| stream.is_some());
        if !has_stream_config
            && parameter_sets
                .iter()
                .any(|set| set.first().is_some_and(|b| b & 0x1f == 7))
            && parameter_sets
                .iter()
                .any(|set| set.first().is_some_and(|b| b & 0x1f == 8))
        {
            let stream = EncodedVideoStreamConfig::new(
                VideoCodec::H264,
                self.config.width,
                self.config.height,
                4,
                parameter_sets,
            )
            .map_err(|_| {
                LinuxVideoEncoderError::InvalidBitstream("invalid encoder parameter sets")
            })?;
            if let Ok(mut configured) = self.stream_config.lock() {
                *configured = Some(Arc::new(stream));
            }
        }
        let duration_ns = frame_duration_ns(self.config);
        let packet = EncodedVideoPacket::new(
            EncodedVideoPacketMetadata {
                sequence: metadata.sequence,
                timestamp_ns: metadata.timestamp_ns,
                duration_ns,
                keyframe: Some(matches!(frame_type, FrameType::IDR | FrameType::I)),
            },
            packet_bytes,
        )
        .map_err(|error| LinuxVideoEncoderError::Packet(error.to_string()))?;
        self.encoded_packet_bytes_copied = self
            .encoded_packet_bytes_copied
            .saturating_add(packet.payload_len() as u64);
        match self.queue.try_push(packet) {
            Ok(()) => self.frames_output = self.frames_output.saturating_add(1),
            Err(_) => self.frames_dropped = self.frames_dropped.saturating_add(1),
        }
        self.frames_submitted = self.frames_submitted.saturating_add(1);
        Ok(())
    }

    fn finish(&mut self) -> Result<(), LinuxVideoEncoderError> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        if let Some(hardware_encoder) = self.hardware_encoder.as_mut() {
            hardware_encoder
                .finish()
                .map_err(LinuxVideoEncoderError::HardwareBackend)?;
        }
        Ok(())
    }

    fn try_next_packet(&self) -> Option<EncodedVideoPacket> {
        self.queue.try_pop()
    }
}

impl VideoEncoderSessionPort for LinuxVideoEncoder {
    type Packet = EncodedVideoPacket;
    type Error = LinuxVideoEncoderError;

    fn submit_video_frame(&mut self, frame: &VideoFrame) -> Result<(), Self::Error> {
        self.encode(frame)
    }

    fn try_next_encoded_packet(&self) -> Option<Self::Packet> {
        self.try_next_packet()
    }

    fn finish_encoding(&mut self) -> Result<(), Self::Error> {
        self.finish()
    }
}

impl VideoDecoderPort for super::super::NativePlatformAdapters {
    type Request = LinuxVideoDecoderRequest;
    type Session = LinuxVideoDecoder;
    type Error = LinuxVideoEncoderError;

    fn open_video_decoder(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        if request.stream_config.codec() != VideoCodec::H264 {
            return Err(LinuxVideoEncoderError::UnsupportedCodec(
                request.stream_config.codec(),
            ));
        }
        if request.frame_queue_capacity == 0 {
            return Err(LinuxVideoEncoderError::InvalidConfiguration(
                "decoded frame queue capacity must be non-zero",
            ));
        }
        if request.stream_config.width() % 2 != 0 || request.stream_config.height() % 2 != 0 {
            return Err(LinuxVideoEncoderError::InvalidConfiguration(
                "NV12 H.264 decode requires even width and height",
            ));
        }
        let frames = Arc::new(ArrayQueue::new(request.frame_queue_capacity));
        let hardware_metrics = Arc::new(H264HardwareDecoderMetrics::default());
        let mut hardware_fallback_reason = None;
        if request.acceleration != HardwareAccelerationPolicy::SoftwareOnly {
            match probe_h264_hardware_decoder(
                request.stream_config.width(),
                request.stream_config.height(),
            ) {
                Ok(device) => {
                    match FfmpegH264Decoder::open(
                        &device,
                        &request.stream_config,
                        Arc::clone(&frames),
                        Arc::clone(&hardware_metrics),
                    ) {
                        Ok(hardware_decoder) => {
                            let backend = match device {
                                H264HardwareDecoderDevice::Nvdec { .. } => {
                                    LinuxVideoCodecBackend::FfmpegNvdec
                                }
                                H264HardwareDecoderDevice::Qsv { .. } => {
                                    LinuxVideoCodecBackend::FfmpegQsv
                                }
                                H264HardwareDecoderDevice::Vaapi { .. } => {
                                    LinuxVideoCodecBackend::FfmpegVaapi
                                }
                                H264HardwareDecoderDevice::VulkanVideo { .. } => {
                                    LinuxVideoCodecBackend::FfmpegVulkanVideo
                                }
                            };
                            return Ok(LinuxVideoDecoder {
                                decoder: None,
                                hardware_decoder: Some(hardware_decoder),
                                hardware_metrics,
                                backend,
                                stream_config: request.stream_config,
                                hardware_fallback_reason: None,
                                frames,
                                frames_output: 0,
                                frames_dropped: 0,
                                finished: false,
                            });
                        }
                        Err(error) => {
                            if request.acceleration == HardwareAccelerationPolicy::RequireHardware {
                                return Err(LinuxVideoEncoderError::HardwareRequired(error));
                            }
                            hardware_fallback_reason = Some(format!(
                                "hardware decoder probe succeeded, but the FFmpeg session could not start: {error}"
                            ));
                        }
                    }
                }
                Err(reason) => {
                    if request.acceleration == HardwareAccelerationPolicy::RequireHardware {
                        return Err(LinuxVideoEncoderError::HardwareRequired(reason));
                    }
                    hardware_fallback_reason = Some(reason);
                }
            }
        }
        let decoder = Decoder::with_api_config(OpenH264API::from_source(), Default::default())
            .map_err(|error| LinuxVideoEncoderError::OpenH264(error.to_string()))?;
        Ok(LinuxVideoDecoder {
            decoder: Some(decoder),
            hardware_decoder: None,
            hardware_metrics,
            backend: LinuxVideoCodecBackend::OpenH264Software,
            stream_config: request.stream_config,
            hardware_fallback_reason,
            frames,
            frames_output: 0,
            frames_dropped: 0,
            finished: false,
        })
    }
}

impl LinuxVideoDecoder {
    pub fn backend(&self) -> LinuxVideoCodecBackend {
        self.backend
    }

    pub fn hardware_fallback_reason(&self) -> Option<&str> {
        self.hardware_fallback_reason.as_deref()
    }

    pub fn metrics(&self) -> LinuxVideoDecoderMetrics {
        LinuxVideoDecoderMetrics {
            backend: self.backend,
            hardware_fallback_reason: self.hardware_fallback_reason.clone(),
            frames_output: self
                .frames_output
                .saturating_add(self.hardware_metrics.frames_output.load(Ordering::Relaxed)),
            frames_dropped: self
                .frames_dropped
                .saturating_add(self.hardware_metrics.frames_dropped.load(Ordering::Relaxed)),
            hardware_input_bytes_written: self
                .hardware_metrics
                .input_bytes_written
                .load(Ordering::Relaxed),
            hardware_output_bytes_copied: self
                .hardware_metrics
                .output_bytes_copied
                .load(Ordering::Relaxed),
            queued_frames: self.frames.len(),
        }
    }

    fn decode(&mut self, packet: &EncodedVideoPacket) -> Result<(), LinuxVideoEncoderError> {
        if self.finished {
            return Err(LinuxVideoEncoderError::DecoderFinished);
        }
        let bytes = packet
            .data()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| packet.segments().flat_map(<[u8]>::iter).copied().collect());
        let annex_b =
            length_prefixed_to_annex_b(&bytes, self.stream_config.nal_unit_length_bytes())?;
        if let Some(hardware_decoder) = self.hardware_decoder.as_mut() {
            hardware_decoder
                .submit(&annex_b, packet.metadata)
                .map_err(LinuxVideoEncoderError::HardwareBackend)?;
            return Ok(());
        }
        let decoder = self.decoder.as_mut().ok_or_else(|| {
            LinuxVideoEncoderError::OpenH264("software decoder is unavailable".into())
        })?;
        let decoded = decoder
            .decode(&annex_b)
            .map_err(|error| LinuxVideoEncoderError::OpenH264(error.to_string()))?;
        if let Some(decoded) = decoded {
            let frame = decoded_to_nv12(&decoded, packet.metadata)?;
            match self.frames.push(frame) {
                Ok(()) => self.frames_output = self.frames_output.saturating_add(1),
                Err(_) => self.frames_dropped = self.frames_dropped.saturating_add(1),
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), LinuxVideoEncoderError> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        if let Some(hardware_decoder) = self.hardware_decoder.as_mut() {
            hardware_decoder
                .finish()
                .map_err(LinuxVideoEncoderError::HardwareBackend)?;
        }
        Ok(())
    }
}

impl VideoDecoderSessionPort for LinuxVideoDecoder {
    type Packet = EncodedVideoPacket;
    type Error = LinuxVideoEncoderError;

    fn submit_encoded_packet(&mut self, packet: &Self::Packet) -> Result<(), Self::Error> {
        self.decode(packet)
    }

    fn try_next_decoded_frame(&self) -> Option<VideoFrame> {
        self.frames.pop()
    }

    fn finish_decoding(&mut self) -> Result<(), Self::Error> {
        self.finish()
    }
}

struct FrameView<'a> {
    planes: Vec<&'a [u8]>,
    strides: Vec<usize>,
}

fn frame_view(frame: &VideoFrame) -> Result<FrameView<'_>, LinuxVideoEncoderError> {
    let format = &frame.metadata().format;
    if let Some(cpu) = frame.cpu_bytes() {
        let mut planes = Vec::with_capacity(format.planes.len());
        let mut strides = Vec::with_capacity(format.planes.len());
        for layout in &format.planes {
            let offset = layout.offset.ok_or_else(|| {
                LinuxVideoEncoderError::InvalidFrame("CPU plane has no byte offset".into())
            })?;
            let length = layout.row_stride.checked_mul(layout.rows).ok_or_else(|| {
                LinuxVideoEncoderError::InvalidFrame("plane byte range overflow".into())
            })?;
            let end = offset.checked_add(length).ok_or_else(|| {
                LinuxVideoEncoderError::InvalidFrame("plane byte range overflow".into())
            })?;
            let plane = cpu.get(offset..end).ok_or_else(|| {
                LinuxVideoEncoderError::InvalidFrame("plane exceeds CPU storage".into())
            })?;
            planes.push(plane);
            strides.push(layout.row_stride);
        }
        return Ok(FrameView { planes, strides });
    }
    let resource = frame.native_resource().ok_or_else(|| {
        LinuxVideoEncoderError::InvalidFrame("frame has neither CPU data nor native storage".into())
    })?;
    let native = resource.as_any();
    if let Some(capture) = native.downcast_ref::<LinuxV4l2NativeVideoFrame>() {
        native_frame_view(
            format,
            capture.plane_count(),
            |i| capture.plane_bytes(i),
            |i| capture.plane_row_stride(i),
        )
    } else if let Some(capture) = native.downcast_ref::<LinuxPipeWireNativeVideoFrame>() {
        native_frame_view(
            format,
            capture.plane_count(),
            |i| capture.plane_bytes(i),
            |i| capture.plane_row_stride(i),
        )
    } else if let Some(capture) = native.downcast_ref::<LinuxPortalNativeVideoFrame>() {
        native_frame_view(
            format,
            capture.plane_count(),
            |i| capture.plane_bytes(i),
            |i| capture.plane_row_stride(i),
        )
    } else {
        Err(LinuxVideoEncoderError::InvalidFrame(
            "unsupported Linux native frame owner".into(),
        ))
    }
}

fn native_frame_view<'a>(
    format: &VideoFormat,
    count: usize,
    get_plane: impl Fn(usize) -> Option<&'a [u8]>,
    get_stride: impl Fn(usize) -> Option<usize>,
) -> Result<FrameView<'a>, LinuxVideoEncoderError> {
    if count < format.planes.len() {
        return Err(LinuxVideoEncoderError::InvalidFrame(
            "native frame exposes fewer planes than its pixel format".into(),
        ));
    }
    let mut planes = Vec::with_capacity(format.planes.len());
    let mut strides = Vec::with_capacity(format.planes.len());
    for (index, layout) in format.planes.iter().enumerate() {
        let plane = get_plane(index).ok_or_else(|| {
            LinuxVideoEncoderError::InvalidFrame(format!("native plane {index} is not CPU-mapped"))
        })?;
        let stride = get_stride(index).unwrap_or(layout.row_stride);
        let required = stride.checked_mul(layout.rows).ok_or_else(|| {
            LinuxVideoEncoderError::InvalidFrame("native plane byte range overflow".into())
        })?;
        if plane.len() < required {
            return Err(LinuxVideoEncoderError::InvalidFrame(format!(
                "native plane {index} has {} bytes, requires {required}",
                plane.len()
            )));
        }
        planes.push(&plane[..required]);
        strides.push(stride);
    }
    Ok(FrameView { planes, strides })
}

fn convert_to_i420(
    format: &VideoFormat,
    view: &FrameView<'_>,
) -> Result<(Vec<u8>, usize), LinuxVideoEncoderError> {
    let width = format.width as usize;
    let height = format.height as usize;
    if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(LinuxVideoEncoderError::InvalidConfiguration(
            "I420 conversion requires even dimensions",
        ));
    }
    let luma_len = width
        .checked_mul(height)
        .ok_or_else(|| LinuxVideoEncoderError::InvalidFrame("frame dimensions overflow".into()))?;
    let chroma_len = luma_len / 4;
    let mut output = vec![128_u8; luma_len + chroma_len * 2];
    let (y_out, chroma) = output.split_at_mut(luma_len);
    let (u_out, v_out) = chroma.split_at_mut(chroma_len);
    let bytes_read = match format.pixel_format {
        PixelFormat::Nv12 => {
            let y = *view
                .planes
                .first()
                .ok_or(LinuxVideoEncoderError::InvalidFrame(
                    "NV12 has no Y plane".into(),
                ))?;
            let uv = *view
                .planes
                .get(1)
                .ok_or(LinuxVideoEncoderError::InvalidFrame(
                    "NV12 has no UV plane".into(),
                ))?;
            let ys = view.strides[0];
            let uvs = view.strides[1];
            for row in 0..height {
                y_out[row * width..(row + 1) * width]
                    .copy_from_slice(&y[row * ys..row * ys + width]);
            }
            for row in 0..height / 2 {
                for col in 0..width / 2 {
                    u_out[row * (width / 2) + col] = uv[row * uvs + col * 2];
                    v_out[row * (width / 2) + col] = uv[row * uvs + col * 2 + 1];
                }
            }
            width * height + width * (height / 2)
        }
        PixelFormat::Yuyv => {
            let src = view.planes[0];
            let stride = view.strides[0];
            for row in 0..height {
                let src_row = &src[row * stride..row * stride + width * 2];
                for col in 0..width / 2 {
                    y_out[row * width + col * 2] = src_row[col * 4];
                    y_out[row * width + col * 2 + 1] = src_row[col * 4 + 2];
                    if row % 2 == 0 {
                        let out = (row / 2) * (width / 2) + col;
                        u_out[out] = (u16::from(src_row[col * 4 + 1])
                            + u16::from(src[(row + 1) * stride + col * 4 + 1]))
                        .div_ceil(2) as u8;
                        v_out[out] = (u16::from(src_row[col * 4 + 3])
                            + u16::from(src[(row + 1) * stride + col * 4 + 3]))
                        .div_ceil(2) as u8;
                    }
                }
            }
            width * 2 * height
        }
        PixelFormat::Bgra8 | PixelFormat::Rgba8 => {
            let src = view.planes[0];
            let stride = view.strides[0];
            let bgra = format.pixel_format == PixelFormat::Bgra8;
            for row in 0..height {
                for col in 0..width {
                    let p = row * stride + col * 4;
                    let (r, g, b) = if bgra {
                        (src[p + 2], src[p + 1], src[p])
                    } else {
                        (src[p], src[p + 1], src[p + 2])
                    };
                    y_out[row * width + col] = rgb_to_yuv(r, g, b).0;
                }
            }
            for row in (0..height).step_by(2) {
                for col in (0..width).step_by(2) {
                    let mut u_sum = 0_i32;
                    let mut v_sum = 0_i32;
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let p = (row + dy) * stride + (col + dx) * 4;
                            let (r, g, b) = if bgra {
                                (src[p + 2], src[p + 1], src[p])
                            } else {
                                (src[p], src[p + 1], src[p + 2])
                            };
                            let (_, u, v) = rgb_to_yuv(r, g, b);
                            u_sum += i32::from(u);
                            v_sum += i32::from(v);
                        }
                    }
                    let out = (row / 2) * (width / 2) + col / 2;
                    u_out[out] = ((u_sum + 2) / 4) as u8;
                    v_out[out] = ((v_sum + 2) / 4) as u8;
                }
            }
            width * 4 * height
        }
        other => return Err(LinuxVideoEncoderError::UnsupportedPixelFormat(other)),
    };
    Ok((output, bytes_read))
}

fn rgb_to_yuv(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let r = i32::from(r);
    let g = i32::from(g);
    let b = i32::from(b);
    let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (
        y.clamp(0, 255) as u8,
        u.clamp(0, 255) as u8,
        v.clamp(0, 255) as u8,
    )
}

fn i420_to_nv12(
    i420: &[u8],
    width: usize,
    height: usize,
) -> Result<Vec<u8>, LinuxVideoEncoderError> {
    let luma_len = width
        .checked_mul(height)
        .ok_or_else(|| LinuxVideoEncoderError::InvalidFrame("frame dimensions overflow".into()))?;
    let chroma_len = luma_len / 4;
    if !width.is_multiple_of(2)
        || !height.is_multiple_of(2)
        || i420.len() != luma_len + chroma_len * 2
    {
        return Err(LinuxVideoEncoderError::InvalidFrame(
            "invalid I420 storage for NV12 hardware input".into(),
        ));
    }
    let (y, chroma) = i420.split_at(luma_len);
    let (u, v) = chroma.split_at(chroma_len);
    let mut nv12 = Vec::with_capacity(luma_len + chroma_len * 2);
    nv12.extend_from_slice(y);
    for index in 0..chroma_len {
        nv12.push(u[index]);
        nv12.push(v[index]);
    }
    Ok(nv12)
}

fn copy_to_tightly_packed_nv12(
    view: &FrameView<'_>,
    width: usize,
    height: usize,
) -> Result<(Vec<u8>, usize), LinuxVideoEncoderError> {
    if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(LinuxVideoEncoderError::InvalidConfiguration(
            "NV12 hardware input requires even dimensions",
        ));
    }
    let y = view
        .planes
        .first()
        .ok_or_else(|| LinuxVideoEncoderError::InvalidFrame("NV12 has no Y plane".into()))?;
    let uv = view
        .planes
        .get(1)
        .ok_or_else(|| LinuxVideoEncoderError::InvalidFrame("NV12 has no UV plane".into()))?;
    let y_stride = *view
        .strides
        .first()
        .ok_or_else(|| LinuxVideoEncoderError::InvalidFrame("NV12 has no Y stride".into()))?;
    let uv_stride = *view
        .strides
        .get(1)
        .ok_or_else(|| LinuxVideoEncoderError::InvalidFrame("NV12 has no UV stride".into()))?;
    if y_stride < width || uv_stride < width {
        return Err(LinuxVideoEncoderError::InvalidFrame(
            "NV12 row stride is smaller than the visible row".into(),
        ));
    }
    let luma_len = width
        .checked_mul(height)
        .ok_or_else(|| LinuxVideoEncoderError::InvalidFrame("frame dimensions overflow".into()))?;
    let mut packed = Vec::with_capacity(luma_len + luma_len / 2);
    for row in 0..height {
        packed.extend_from_slice(&y[row * y_stride..row * y_stride + width]);
    }
    for row in 0..height / 2 {
        packed.extend_from_slice(&uv[row * uv_stride..row * uv_stride + width]);
    }
    let visible_bytes = luma_len + luma_len / 2;
    Ok((packed, visible_bytes))
}

fn frame_duration_ns(config: VideoEncoderConfig) -> u64 {
    (1_000_000_000_u128.saturating_mul(config.frame_rate_denominator as u128)
        / config.frame_rate_numerator as u128)
        .min(u64::MAX as u128) as u64
}

fn openh264_encoder_config(
    config: VideoEncoderConfig,
) -> Result<EncoderConfig, LinuxVideoEncoderError> {
    if config.frame_rate_numerator == 0
        || config.frame_rate_denominator == 0
        || config.target_bitrate_bps == 0
        || config.keyframe_interval == 0
    {
        return Err(LinuxVideoEncoderError::InvalidConfiguration(
            "frame rate, bitrate, and keyframe interval must be non-zero",
        ));
    }
    let profile = match config.profile {
        VideoCodecProfile::H264Baseline => Profile::Baseline,
        VideoCodecProfile::H264Main => Profile::Main,
        VideoCodecProfile::H264High => Profile::High,
        _ => return Err(LinuxVideoEncoderError::UnsupportedCodec(config.codec)),
    };
    let fps = config.frame_rate_numerator as f32 / config.frame_rate_denominator as f32;
    Ok(EncoderConfig::new()
        .bitrate(BitRate::from_bps(config.target_bitrate_bps))
        .max_frame_rate(FrameRate::from_hz(fps))
        // Preserve bitrate control; rate-control skips are tracked separately
        // from frames dropped by the engine's bounded packet queue.
        .skip_frames(true)
        .profile(profile)
        .intra_frame_period(IntraFramePeriod::from_num_frames(config.keyframe_interval)))
}

fn split_annex_b(data: &[u8]) -> Result<Vec<&[u8]>, LinuxVideoEncoderError> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i..].starts_with(&[0, 0, 0, 1]) {
            starts.push((i, 4));
            i += 4;
        } else if data[i..].starts_with(&[0, 0, 1]) {
            starts.push((i, 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    if starts.is_empty() {
        return if data.first().is_some_and(|byte| byte & 0x1f != 0) {
            Ok(vec![data])
        } else {
            Err(LinuxVideoEncoderError::InvalidBitstream(
                "no Annex-B start code or NAL header",
            ))
        };
    }
    let mut nals = Vec::with_capacity(starts.len());
    for index in 0..starts.len() {
        let start = starts[index].0 + starts[index].1;
        let end = starts.get(index + 1).map_or(data.len(), |next| next.0);
        let nal = data
            .get(start..end)
            .ok_or(LinuxVideoEncoderError::InvalidBitstream(
                "invalid NAL range",
            ))?;
        let nal = nal.strip_suffix(&[0]).unwrap_or(nal);
        if !nal.is_empty() {
            nals.push(nal);
        }
    }
    if nals.is_empty() {
        return Err(LinuxVideoEncoderError::InvalidBitstream(
            "empty Annex-B frame",
        ));
    }
    Ok(nals)
}

fn length_prefixed_to_annex_b(
    data: &[u8],
    length_size: u8,
) -> Result<Vec<u8>, LinuxVideoEncoderError> {
    let length_size = usize::from(length_size);
    if !(1..=4).contains(&length_size) {
        return Err(LinuxVideoEncoderError::InvalidBitstream(
            "NAL length field must be 1 to 4 bytes",
        ));
    }
    let mut input = data;
    let mut output = Vec::with_capacity(data.len() + 16);
    while !input.is_empty() {
        if input.len() < length_size {
            return Err(LinuxVideoEncoderError::InvalidBitstream(
                "truncated NAL length field",
            ));
        }
        let mut nal_len = 0_usize;
        for byte in &input[..length_size] {
            nal_len = nal_len
                .checked_mul(256)
                .and_then(|v| v.checked_add(usize::from(*byte)))
                .ok_or(LinuxVideoEncoderError::InvalidBitstream(
                    "NAL length overflow",
                ))?;
        }
        input = &input[length_size..];
        if nal_len == 0 || nal_len > input.len() {
            return Err(LinuxVideoEncoderError::InvalidBitstream(
                "NAL length exceeds packet",
            ));
        }
        output.extend_from_slice(&[0, 0, 0, 1]);
        output.extend_from_slice(&input[..nal_len]);
        input = &input[nal_len..];
    }
    Ok(output)
}

fn decoded_to_nv12(
    decoded: &impl YUVSource,
    packet: EncodedVideoPacketMetadata,
) -> Result<VideoFrame, LinuxVideoEncoderError> {
    let (width, height) = decoded.dimensions();
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err(LinuxVideoEncoderError::InvalidFrame(
            "decoded I420 dimensions must be positive and even".into(),
        ));
    }
    let (ys, us, vs) = decoded.strides();
    let luma_len = width.checked_mul(height).ok_or_else(|| {
        LinuxVideoEncoderError::InvalidFrame("decoded frame dimensions overflow".into())
    })?;
    let mut bytes = vec![0; luma_len + luma_len / 2];
    for row in 0..height {
        bytes[row * width..(row + 1) * width]
            .copy_from_slice(&decoded.y()[row * ys..row * ys + width]);
    }
    for row in 0..height / 2 {
        for col in 0..width / 2 {
            let dst = luma_len + row * width + col * 2;
            bytes[dst] = decoded.u()[row * us + col];
            bytes[dst + 1] = decoded.v()[row * vs + col];
        }
    }
    let format = VideoFormat {
        pixel_format: PixelFormat::Nv12,
        width: width as u32,
        height: height as u32,
        planes: vec![
            VideoPlaneLayout {
                offset: Some(0),
                row_stride: width,
                rows: height,
            },
            VideoPlaneLayout {
                offset: Some(luma_len),
                row_stride: width,
                rows: height / 2,
            },
        ],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: packet.sequence,
            timestamp_ns: packet.timestamp_ns,
            clock_domain: superiorteams_media_core::clock::TimestampClockDomain::Unknown,
            format,
        },
        Arc::<[u8]>::from(bytes),
    )
    .map_err(|error| LinuxVideoEncoderError::InvalidFrame(error.to_string()))
}
