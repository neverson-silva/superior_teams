mod audio_check;
mod call_audio;
mod human_framing;
mod person_segmentation;

use crate::macos::MacCoreVideoOutputPool;
use crate::{
    ImportedMetalFrame, MacMetalCompositionSubmission, MacMetalCompositionTile, MacMetalDrawable,
    MacMetalFrameImportError, MacMetalFrameImporter, MacMetalPresentationSubmission,
    MacMetalVideoProcessError, MacMetalVideoProcessor, MacMetalVideoSubmission,
    MacMetalYuvConversion,
};
use crate::{
    MacAudioDirection, MacCameraDeviceInfo, discover_audio_devices, discover_cameras,
    request_camera_access, request_microphone_access,
};
use std::sync::mpsc::Receiver;
use std::{rc::Rc, sync::Arc};
use superiorteams_media_application::ports::foundation::{
    AudioEndpoints, CameraAccess, DeviceInventoryPort, MicrophoneAccess, PermissionPort,
};
use superiorteams_media_application::ports::gpu_video::{
    GpuVideoPort, NativeFrameImportPort, VideoCompositorPort, VideoPresentationPort,
    VideoProcessingPort,
};

use super::NativePlatformAdapters;
use crate::{
    MacAudioBlock, MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError,
    MacAudioCaptureMetrics, MacCameraCapture, MacCameraCaptureError, MacCameraCaptureMetrics,
    MacCameraFormatRequest, MacSystemAudioCapture, MacSystemAudioCaptureError,
};
use crate::{
    MacAudioPlayback, MacAudioPlaybackBuffer, MacAudioPlaybackBufferUnavailable,
    MacAudioPlaybackConfig, MacAudioPlaybackError, MacAudioPlaybackMetrics,
    MacAudioPlaybackSubmitError,
};
use crate::{
    MacScreenCapture, MacScreenCaptureConfig, MacScreenCaptureError, MacScreenCaptureMetrics,
    MacScreenCapturePicker, MacScreenCaptureTarget,
};
use crate::{
    MacVideoDecoder, MacVideoDecoderError, MacVideoDecoderOutputPixelFormat, MacVideoEncoder,
    MacVideoEncoderError,
};
use superiorteams_media_application::ports::audio::{
    AudioCaptureSessionPort, MicrophoneCapturePort, SystemAudioCapturePort,
};
use superiorteams_media_application::ports::audio::{
    AudioPlaybackBufferPort, AudioPlaybackPort, BufferedAudioPlaybackSessionPort,
};
use superiorteams_media_application::ports::camera_video::{
    CameraCapturePort, CameraCaptureSessionPort, VideoFrameCaptureSessionPort,
};
use superiorteams_media_application::ports::screen_sharing::{
    ScreenCapturePausePort, ScreenCapturePort, ScreenCaptureSessionPort, ScreenPickerCapturePort,
};
use superiorteams_media_application::ports::session::ManagedMediaSessionPort;
use superiorteams_media_application::ports::video_codec::{
    VideoDecoderPort, VideoDecoderSessionPort, VideoEncoderFramePoolPort, VideoEncoderPort,
    VideoEncoderSessionPort,
};
use superiorteams_media_application::ports::video_io::{
    MAX_VIDEO_PREVIEW_PIXELS, RealtimeVideoDecoder, RealtimeVideoEncoder, VideoBackgroundImage,
    VideoCaptureRequest, VideoCaptureSession, VideoIoError, VideoIoPort, VideoPreviewFrame,
    VideoPreviewProcessor, VideoProcessingSettings, VideoSourceId, VideoSourceInfo,
    VideoSourceKind, video_preview_pixels,
};
use superiorteams_media_core::audio::{AudioDirection, AudioEndpoint};
use superiorteams_media_core::codec::{
    EncodedVideoPacket, EncodedVideoStreamConfig, HardwareAccelerationPolicy, VideoEncoderConfig,
};
use superiorteams_media_core::frame::{PixelFormat, VideoFrame};

#[derive(Clone, Debug)]
pub struct MacCameraCaptureRequest {
    pub device_index: usize,
    pub device_id: Option<String>,
    pub format: Option<MacCameraFormatRequest>,
    pub queue_capacity: usize,
}

impl MacCameraCaptureRequest {
    pub fn by_index(device_index: usize, queue_capacity: usize) -> Self {
        Self {
            device_index,
            device_id: None,
            format: None,
            queue_capacity,
        }
    }

    pub fn by_unique_id(device_id: impl Into<String>, queue_capacity: usize) -> Self {
        Self {
            device_index: 0,
            device_id: Some(device_id.into()),
            format: None,
            queue_capacity,
        }
    }
}

impl CameraCapturePort for NativePlatformAdapters {
    type Request = MacCameraCaptureRequest;
    type Session = MacCameraCapture;
    type Error = MacCameraCaptureError;

    fn start_camera(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        match (request.device_id, request.format) {
            (Some(id), Some(format)) => MacCameraCapture::start_with_unique_id_and_format(
                id,
                format,
                request.queue_capacity,
            ),
            (Some(id), None) => MacCameraCapture::start_with_unique_id(id, request.queue_capacity),
            (None, Some(format)) => MacCameraCapture::start_with_format(
                request.device_index,
                format,
                request.queue_capacity,
            ),
            (None, None) => MacCameraCapture::start(request.device_index, request.queue_capacity),
        }
    }
}

impl ManagedMediaSessionPort for MacCameraCapture {
    type Metrics = MacCameraCaptureMetrics;
    type Error = MacCameraCaptureError;

    fn metrics(&self) -> Self::Metrics {
        MacCameraCapture::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        MacCameraCapture::stop(self)
    }
}

impl VideoFrameCaptureSessionPort for MacCameraCapture {
    fn try_next_frame(&self) -> Option<VideoFrame> {
        MacCameraCapture::try_next_frame(self)
    }
}

impl CameraCaptureSessionPort for MacCameraCapture {}

impl MicrophoneCapturePort for NativePlatformAdapters {
    type Request = MacAudioCaptureConfig;
    type Session = MacAudioCapture;
    type Error = MacAudioCaptureError;

    fn start_microphone(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        match request.device_id() {
            Some(id) => MacAudioCapture::start_with_device_id(id, request),
            None => MacAudioCapture::start_default(request),
        }
    }
}

impl SystemAudioCapturePort for NativePlatformAdapters {
    type Request = MacAudioCaptureConfig;
    type Session = MacSystemAudioCapture;
    type Error = MacSystemAudioCaptureError;

    fn start_system_audio(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        MacSystemAudioCapture::start(request)
    }
}

impl ManagedMediaSessionPort for MacAudioCapture {
    type Metrics = MacAudioCaptureMetrics;
    type Error = MacAudioCaptureError;

    fn metrics(&self) -> Self::Metrics {
        MacAudioCapture::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        MacAudioCapture::stop(self)
    }
}

impl AudioCaptureSessionPort for MacAudioCapture {
    type Block = MacAudioBlock;

    fn format(&self) -> Option<superiorteams_media_core::audio::AudioFormat> {
        Some(MacAudioCapture::format(self))
    }

    fn try_next_block(&mut self) -> Option<Self::Block> {
        MacAudioCapture::try_next_block(self)
    }
}

impl ManagedMediaSessionPort for MacSystemAudioCapture {
    type Metrics = MacAudioCaptureMetrics;
    type Error = MacSystemAudioCaptureError;

    fn metrics(&self) -> Self::Metrics {
        MacSystemAudioCapture::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        MacSystemAudioCapture::stop(self)
    }
}

impl AudioCaptureSessionPort for MacSystemAudioCapture {
    type Block = MacAudioBlock;

    fn format(&self) -> Option<superiorteams_media_core::audio::AudioFormat> {
        Some(MacSystemAudioCapture::format(self))
    }

    fn try_next_block(&mut self) -> Option<Self::Block> {
        MacSystemAudioCapture::try_next_block(self)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum MacScreenCaptureRequest {
    Display(usize, MacScreenCaptureConfig),
    Window(u32, MacScreenCaptureConfig),
}

impl ScreenCapturePort for NativePlatformAdapters {
    type Request = MacScreenCaptureRequest;
    type Session = MacScreenCapture;
    type Error = MacScreenCaptureError;

    fn start_screen_capture(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        match request {
            MacScreenCaptureRequest::Display(index, config) => {
                MacScreenCapture::start_display(index, config)
            }
            MacScreenCaptureRequest::Window(id, config) => {
                MacScreenCapture::start_window(id, config)
            }
        }
    }
}

impl ScreenPickerCapturePort for MacScreenCapturePicker {
    type Request = MacScreenCaptureConfig;
    type Session = MacScreenCapture;
    type Error = MacScreenCaptureError;

    fn poll_screen_capture(
        &mut self,
        request: Self::Request,
    ) -> Result<Option<Self::Session>, Self::Error> {
        self.try_start_capture(request)
    }
}

impl ManagedMediaSessionPort for MacScreenCapture {
    type Metrics = MacScreenCaptureMetrics;
    type Error = MacScreenCaptureError;

    fn metrics(&self) -> Self::Metrics {
        MacScreenCapture::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        MacScreenCapture::stop(self)
    }
}

impl ScreenCaptureSessionPort for MacScreenCapture {
    type Source = MacScreenCaptureTarget;

    fn source(&self) -> &Self::Source {
        self.target()
    }

    fn try_next_screen_frame(&mut self) -> Result<Option<VideoFrame>, Self::Error> {
        Ok(self.try_next_frame())
    }
}

impl ScreenCapturePausePort for MacScreenCapture {
    fn pause(&mut self) -> Result<(), Self::Error> {
        MacScreenCapture::pause(self)
    }

    fn resume(&mut self) -> Result<(), Self::Error> {
        MacScreenCapture::resume(self)
    }
}

impl AudioPlaybackPort for NativePlatformAdapters {
    type Request = MacAudioPlaybackConfig;
    type Session = MacAudioPlayback;
    type Error = MacAudioPlaybackError;

    fn start_playback(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        match request.device_id() {
            Some(id) => MacAudioPlayback::start_with_device_id(id, request),
            None => MacAudioPlayback::start_default(request),
        }
    }
}

impl ManagedMediaSessionPort for MacAudioPlayback {
    type Metrics = MacAudioPlaybackMetrics;
    type Error = MacAudioPlaybackError;

    fn metrics(&self) -> Self::Metrics {
        MacAudioPlayback::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        MacAudioPlayback::stop(self)
    }
}

impl BufferedAudioPlaybackSessionPort for MacAudioPlayback {
    type Buffer<'a> = MacAudioPlaybackBuffer;
    type AcquireError = MacAudioPlaybackBufferUnavailable;

    fn playback_format(&self) -> superiorteams_media_core::audio::AudioFormat {
        self.format()
    }

    fn maximum_frames_per_buffer(&self) -> usize {
        MacAudioPlayback::maximum_frames_per_buffer(self)
    }

    fn try_acquire_buffer(&self) -> Result<Self::Buffer<'_>, Self::AcquireError> {
        MacAudioPlayback::try_acquire_buffer(self)
    }

    fn is_acquire_backpressure(error: &Self::AcquireError) -> bool {
        matches!(error, MacAudioPlaybackBufferUnavailable::PoolEmpty)
    }

    fn playback_frames_played(&self) -> u64 {
        MacAudioPlayback::metrics(self).frames_from_queue
    }
}

impl AudioPlaybackBufferPort for MacAudioPlaybackBuffer {
    type SubmitError = MacAudioPlaybackSubmitError;

    fn samples_mut(&mut self) -> &mut [f32] {
        MacAudioPlaybackBuffer::samples_mut(self)
    }

    fn maximum_frames_per_channel(&self) -> usize {
        MacAudioPlaybackBuffer::maximum_frames_per_channel(self)
    }

    fn submit(self, frames_per_channel: usize) -> Result<(), Self::SubmitError> {
        MacAudioPlaybackBuffer::submit(self, frames_per_channel).map(|_| ())
    }

    fn is_submit_backpressure(error: &Self::SubmitError) -> bool {
        matches!(error, MacAudioPlaybackSubmitError::QueueFull)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MacVideoEncoderRequest {
    pub config: VideoEncoderConfig,
    pub packet_queue_capacity: usize,
    pub max_packet_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacVideoEncoderInputRoute {
    Direct,
    MetalBgraRequested,
}

impl MacVideoEncoderRequest {
    /// Select the explicit encoder path from a representative frame of the
    /// just-opened capture session. Re-run this after reopening capture with
    /// different geometry, format or FPS. The host opens the result through
    /// VideoService and creates the bounded source pool for a Metal route.
    pub fn negotiate_native_input(
        mut self,
        frame: &VideoFrame,
    ) -> Result<(Self, MacVideoEncoderInputRoute), MacVideoEncoderError> {
        use superiorteams_media_core::codec::VideoCodecProfile;

        let format = &frame.metadata().format;
        let expected = (self.config.width, self.config.height);
        let actual = (format.width, format.height);
        if actual.0 < expected.0 || actual.1 < expected.1 {
            return Err(MacVideoEncoderError::FrameDimensionsMismatch { expected, actual });
        }
        let storage = MacVideoEncoder::native_input(frame)?;
        let source = format.pixel_format;
        let requested = self.config.input_pixel_format;
        let main10 = self.config.profile == VideoCodecProfile::HevcMain10;
        let route = match (source, requested) {
            (PixelFormat::P010, None | Some(PixelFormat::P010)) if main10 => {
                MacVideoEncoderInputRoute::Direct
            }
            (PixelFormat::P010, _) => {
                return Err(MacVideoEncoderError::InputPixelFormatUnsupported(source));
            }
            (PixelFormat::Nv12 | PixelFormat::Yuyv, Some(PixelFormat::Bgra8)) if !main10 => {
                MacVideoEncoderInputRoute::MetalBgraRequested
            }
            (PixelFormat::Nv12 | PixelFormat::Bgra8 | PixelFormat::Yuyv, None) if !main10 => {
                MacVideoEncoderInputRoute::Direct
            }
            (PixelFormat::Nv12 | PixelFormat::Bgra8 | PixelFormat::Yuyv, Some(expected))
                if !main10 && expected == source =>
            {
                MacVideoEncoderInputRoute::Direct
            }
            (_, Some(expected)) if expected != source => {
                return Err(MacVideoEncoderError::InputPixelFormatMismatch {
                    expected,
                    actual: source,
                });
            }
            _ => return Err(MacVideoEncoderError::InputPixelFormatUnsupported(source)),
        };
        self.config.input_pixel_format = match route {
            MacVideoEncoderInputRoute::Direct => {
                // The legacy NV12/P010 source attributes declare video range.
                // Leave them unset for a full-range source so VT negotiates
                // the original native buffer without a conflicting fourcc hint.
                use objc2_core_video::{
                    CVPixelBufferGetPixelFormatType,
                    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                    kCVPixelFormatType_420YpCbCr10BiPlanarFullRange,
                };
                let full_range = storage.with_pixel_buffer(|buffer| {
                    let fourcc = CVPixelBufferGetPixelFormatType(buffer);
                    fourcc == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
                        || fourcc == kCVPixelFormatType_420YpCbCr10BiPlanarFullRange
                });
                (!full_range).then_some(source)
            }
            MacVideoEncoderInputRoute::MetalBgraRequested => Some(PixelFormat::Bgra8),
        };
        Ok((self, route))
    }
}

#[derive(Clone, Debug)]
pub struct MacVideoDecoderRequest {
    pub stream_config: Arc<EncodedVideoStreamConfig>,
    pub acceleration: HardwareAccelerationPolicy,
    pub frame_queue_capacity: usize,
    pub output_pixel_format: Option<MacVideoDecoderOutputPixelFormat>,
}

impl VideoEncoderPort for NativePlatformAdapters {
    type Request = MacVideoEncoderRequest;
    type Session = MacVideoEncoder;
    type Error = MacVideoEncoderError;

    fn open_video_encoder(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        MacVideoEncoder::new(
            request.config,
            request.packet_queue_capacity,
            request.max_packet_bytes,
        )
    }
}

impl VideoEncoderSessionPort for MacVideoEncoder {
    type Packet = EncodedVideoPacket;
    type Error = MacVideoEncoderError;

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

impl VideoEncoderFramePoolPort for MacVideoEncoder {
    type Pool = MacCoreVideoOutputPool;
    type Error = MacVideoEncoderError;

    fn create_video_encoder_frame_pool(
        &self,
        maximum_buffers: usize,
    ) -> Result<Self::Pool, Self::Error> {
        self.core_video_output_pool(maximum_buffers)
    }
}

impl VideoDecoderPort for NativePlatformAdapters {
    type Request = MacVideoDecoderRequest;
    type Session = MacVideoDecoder;
    type Error = MacVideoDecoderError;

    fn open_video_decoder(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        MacVideoDecoder::new_with_output_pixel_format(
            request.stream_config,
            request.acceleration,
            request.frame_queue_capacity,
            request.output_pixel_format,
        )
    }
}

impl VideoDecoderSessionPort for MacVideoDecoder {
    type Packet = EncodedVideoPacket;
    type Error = MacVideoDecoderError;

    fn submit_encoded_packet(&mut self, packet: &Self::Packet) -> Result<(), Self::Error> {
        self.decode(packet)
    }

    fn try_next_decoded_frame(&self) -> Option<VideoFrame> {
        self.try_next_frame()
    }

    fn finish_decoding(&mut self) -> Result<(), Self::Error> {
        self.finish();
        Ok(())
    }
}

enum MacRealtimeCapture {
    Camera(MacCameraCapture),
    Screen(MacScreenCapture),
}

struct MacRealtimeCaptureSession {
    capture: MacRealtimeCapture,
    camera_frame_interval_ns: Option<u64>,
    last_delivered_camera_timestamp_ns: Option<u64>,
}

impl VideoCaptureSession for MacRealtimeCaptureSession {
    fn try_next_frame(&mut self) -> Result<Option<VideoFrame>, VideoIoError> {
        match &mut self.capture {
            MacRealtimeCapture::Camera(capture) => loop {
                let Some(frame) = capture.try_next_frame() else {
                    return Ok(None);
                };
                let timestamp_ns = frame.metadata().timestamp_ns;
                let too_early = self
                    .last_delivered_camera_timestamp_ns
                    .zip(self.camera_frame_interval_ns)
                    .is_some_and(|(last, interval)| timestamp_ns.saturating_sub(last) < interval);
                if too_early {
                    continue;
                }
                self.last_delivered_camera_timestamp_ns = Some(timestamp_ns);
                return Ok(Some(frame));
            },
            MacRealtimeCapture::Screen(capture) => Ok(capture.try_next_frame()),
        }
    }

    fn stop(&mut self) -> Result<(), VideoIoError> {
        match &mut self.capture {
            MacRealtimeCapture::Camera(capture) => capture
                .stop()
                .map_err(|error| VideoIoError::Adapter(error.to_string())),
            MacRealtimeCapture::Screen(capture) => capture
                .stop()
                .map_err(|error| VideoIoError::Adapter(error.to_string())),
        }
    }
}

struct MetalBgraEncoderInput {
    importer: MacMetalFrameImporter,
    processor: MacMetalVideoProcessor,
    output_pool: MacCoreVideoOutputPool,
    effect_only: bool,
    person_segmenter: Option<person_segmentation::MacPersonSegmenter>,
    human_framer: Option<human_framing::MacHumanFramer>,
}

struct MacRealtimeEncoder {
    encoder: MacVideoEncoder,
    metal_bgra: Option<MetalBgraEncoderInput>,
    background_blur: bool,
    processing: VideoProcessingSettings,
    processing_notice: Option<String>,
    background_effect_failure_reported: bool,
    background_effect_retry_after: Option<std::time::Instant>,
    latest_processed_frame: Option<VideoFrame>,
    background_image: Option<metal::Texture>,
    video_processor: Option<Box<dyn superiorteams_media_core::processing::VideoProcessor>>,
}

impl RealtimeVideoEncoder for MacRealtimeEncoder {
    fn stream_config(&self) -> Option<Arc<EncodedVideoStreamConfig>> {
        self.encoder.stream_config()
    }

    fn set_target_bitrate(&mut self, bitrate_bps: u32) -> Result<(), VideoIoError> {
        self.encoder
            .set_target_bitrate(bitrate_bps)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn request_keyframe(&mut self) -> Result<(), VideoIoError> {
        self.encoder
            .request_keyframe()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn latest_processed_frame(&self) -> Option<VideoFrame> {
        self.latest_processed_frame.clone()
    }

    fn take_processing_notice(&mut self) -> Option<String> {
        self.processing_notice.take()
    }

    fn set_processing(&mut self, settings: VideoProcessingSettings) -> Result<(), VideoIoError> {
        let background_blur_was_enabled = self.background_blur;
        self.background_blur = settings.background_blur;
        self.processing = settings;
        if settings.background_blur && !background_blur_was_enabled {
            self.background_effect_failure_reported = false;
        }
        if self.metal_bgra.is_none() && settings != VideoProcessingSettings::default() {
            let output_pool = self
                .encoder
                .core_video_output_pool(6)
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
            self.metal_bgra = Some(MetalBgraEncoderInput {
                importer: MacMetalFrameImporter::new()
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
                processor: MacMetalVideoProcessor::new()
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
                output_pool,
                effect_only: true,
                person_segmenter: None,
                human_framer: None,
            });
        }
        if settings == VideoProcessingSettings::default()
            && self
                .metal_bgra
                .as_ref()
                .is_some_and(|metal| metal.effect_only)
        {
            self.metal_bgra = None;
            return Ok(());
        }
        let Some(metal) = self.metal_bgra.as_mut() else {
            return Ok(());
        };
        if settings.background_blur {
            if metal.person_segmenter.is_none() {
                match person_segmentation::MacPersonSegmenter::new() {
                    Ok(segmenter) => {
                        metal.person_segmenter = Some(segmenter);
                        self.background_effect_retry_after = None;
                    }
                    Err(detail) => {
                        self.background_effect_retry_after =
                            Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
                        if !self.background_effect_failure_reported {
                            self.processing_notice = Some(format!(
                                "O efeito de fundo não pôde iniciar; a câmera continua disponível. {detail}"
                            ));
                            self.background_effect_failure_reported = true;
                        }
                    }
                }
            }
        } else {
            metal.person_segmenter = None;
            self.background_effect_retry_after = None;
        }
        if settings.auto_framing {
            if metal.human_framer.is_none() {
                match human_framing::MacHumanFramer::new() {
                    Ok(framer) => metal.human_framer = Some(framer),
                    Err(detail) => {
                        self.processing.auto_framing = false;
                        self.processing_notice = Some(format!(
                            "O enquadramento automático não pôde iniciar; a câmera continua sem o efeito. {detail}"
                        ));
                    }
                }
            }
        } else {
            metal.human_framer = None;
        }
        metal.processor.set_processing(
            settings.brightness,
            settings.soft_focus_strength,
            self.background_blur,
        );
        Ok(())
    }

    fn set_background_image(
        &mut self,
        image: Option<Arc<VideoBackgroundImage>>,
    ) -> Result<(), VideoIoError> {
        let Some(image) = image else {
            self.background_image = None;
            return Ok(());
        };
        if self.metal_bgra.is_none() {
            self.set_processing(VideoProcessingSettings {
                background_blur: true,
                ..self.processing
            })?;
        }
        let metal = self
            .metal_bgra
            .as_mut()
            .ok_or(VideoIoError::Unavailable("Metal camera processing"))?;
        self.background_image = Some(
            metal
                .processor
                .upload_rgba_background(image.width, image.height, &image.rgba)
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
        );
        Ok(())
    }

    fn encode(&mut self, frame: &VideoFrame) -> Result<(), VideoIoError> {
        let background_effect_enabled = self.background_blur || self.background_image.is_some();
        let segmenter_missing = self
            .metal_bgra
            .as_ref()
            .is_some_and(|metal| metal.person_segmenter.is_none());
        let retry_is_due = self
            .background_effect_retry_after
            .is_none_or(|retry_after| std::time::Instant::now() >= retry_after);
        if background_effect_enabled && segmenter_missing && retry_is_due {
            match person_segmentation::MacPersonSegmenter::new() {
                Ok(segmenter) => {
                    if let Some(metal) = self.metal_bgra.as_mut() {
                        metal.person_segmenter = Some(segmenter);
                    }
                    self.background_effect_retry_after = None;
                }
                Err(detail) => {
                    self.background_effect_retry_after =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
                    if !self.background_effect_failure_reported {
                        self.processing_notice = Some(format!(
                            "O efeito de fundo não pôde iniciar; a câmera continua disponível. {detail}"
                        ));
                        self.background_effect_failure_reported = true;
                    }
                }
            }
        }
        let external_processor_active = self
            .video_processor
            .as_ref()
            .is_some_and(|processor| !processor.is_passthrough());
        let input = if external_processor_active {
            let processor = self
                .video_processor
                .as_mut()
                .expect("active external video processor is present");
            let resource = frame
                .native_resource()
                .and_then(|r| {
                    r.as_any()
                        .downcast_ref::<crate::macos::MacCoreVideoPixelBuffer>()
                })
                .ok_or_else(|| {
                    VideoIoError::Adapter(
                        "external video processor requires CoreVideo frame".into(),
                    )
                })?;
            let preview = resource.copy_for_preview(frame)?;
            let bgra_bytes = preview_to_bgra_bytes(&preview)?;
            let meta = frame.metadata();
            let cpu_format = superiorteams_media_core::frame::VideoFormat {
                pixel_format: PixelFormat::Bgra8,
                width: preview.width,
                height: preview.height,
                planes: vec![superiorteams_media_core::frame::VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: (preview.width as usize) * 4,
                    rows: preview.height as usize,
                }],
                colorimetry: meta.format.colorimetry,
                bit_depth: 8,
            };
            let cpu_meta = superiorteams_media_core::frame::VideoFrameMetadata {
                sequence: meta.sequence,
                timestamp_ns: meta.timestamp_ns,
                clock_domain: meta.clock_domain,
                format: cpu_format,
            };
            let cpu_frame = VideoFrame::from_cpu(cpu_meta, Arc::<[u8]>::from(bgra_bytes))
                .map_err(|e| VideoIoError::Adapter(e.to_string()))?;
            let processed = processor
                .process(cpu_frame)
                .map_err(|e| VideoIoError::Adapter(e.to_string()))?;
            if let Some(processed_bytes) = processed.cpu_bytes() {
                bgra_bytes_to_core_video_frame(
                    processed_bytes,
                    preview.width as usize,
                    preview.height as usize,
                    meta.sequence,
                    meta.timestamp_ns,
                )?
            } else {
                frame.clone()
            }
        } else if let Some(metal) = self.metal_bgra.as_mut() {
            let matte = if self.background_blur || self.background_image.is_some() {
                let result = metal.person_segmenter.as_mut().map_or_else(
                    || Err("Vision person segmenter is unavailable".to_owned()),
                    |segmenter| segmenter.mask_for_frame(frame),
                );
                match result {
                    Ok(mask) => {
                        if mask.is_some() {
                            self.background_effect_failure_reported = false;
                        }
                        mask
                    }
                    Err(detail) => {
                        // A timed-out or transient Vision result must not
                        // permanently switch the meeting encoder to its raw
                        // camera route. Keep the bounded worker alive so a
                        // later valid mask can restore the effect.
                        if !self.background_effect_failure_reported {
                            let effect = if self.background_image.is_some() {
                                "O plano de fundo não pôde continuar"
                            } else {
                                "O desfoque de fundo não pôde continuar"
                            };
                            self.processing_notice =
                                Some(format!("{effect}; a câmera continua disponível. {detail}"));
                            self.background_effect_failure_reported = true;
                        }
                        None
                    }
                }
            } else {
                None
            };
            let crop = if self.processing.auto_framing {
                let result = metal
                    .human_framer
                    .as_mut()
                    .ok_or_else(|| "Vision human framer was not initialized".to_owned())
                    .and_then(|framer| framer.crop_for_frame(frame));
                match result {
                    Ok(crop) => crop,
                    Err(detail) => {
                        self.processing.auto_framing = false;
                        metal.human_framer = None;
                        self.processing_notice = Some(format!(
                            "O enquadramento automático não pôde continuar; a câmera continua sem o efeito. {detail}"
                        ));
                        None
                    }
                }
            } else {
                None
            };
            let frame_dims = (
                frame.metadata().format.width,
                frame.metadata().format.height,
            );
            if metal.output_pool.dimensions() != frame_dims {
                metal.output_pool =
                    crate::macos::MacCoreVideoOutputPool::new_bgra(frame_dims.0, frame_dims.1, 4)
                        .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
            }
            let imported = metal
                .importer
                .import_frame(frame)
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
            let conversion =
                MacMetalYuvConversion::resolve_colorimetry(frame.metadata().format.colorimetry);
            let mut submissions = Vec::with_capacity(3);
            submissions.push(
                metal
                    .processor
                    .submit_imported_to_core_video(
                        imported,
                        conversion.conversion,
                        &metal.output_pool,
                    )
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
            );
            let mut processed = submissions[0].output_video_frame().ok_or_else(|| {
                VideoIoError::Adapter("Metal conversion produced no frame".into())
            })?;
            if let Some(matte) = matte.as_ref() {
                let submission = if let Some(background) = self.background_image.as_ref() {
                    metal.processor.submit_background_replace_to_core_video(
                        &processed,
                        matte,
                        background,
                        &metal.output_pool,
                    )
                } else {
                    metal.processor.submit_background_blur_to_core_video(
                        &processed,
                        matte,
                        &metal.output_pool,
                    )
                };
                let submission =
                    submission.map_err(|error| VideoIoError::Adapter(error.to_string()))?;
                processed = submission.output_video_frame().ok_or_else(|| {
                    VideoIoError::Adapter("Metal background effect produced no frame".into())
                })?;
                submissions.push(submission);
            }
            if let Some(crop) = crop {
                let result = metal.processor.submit_auto_frame_to_core_video(
                    &processed,
                    crop,
                    &metal.output_pool,
                );
                match result {
                    Ok(submission) => {
                        submissions.push(submission);
                    }
                    Err(error) => {
                        self.processing.auto_framing = false;
                        metal.human_framer = None;
                        self.processing_notice = Some(format!(
                            "O enquadramento automático falhou; a câmera continua sem o efeito. {error}"
                        ));
                    }
                }
            }
            let final_submission = submissions
                .pop()
                .expect("the initial Metal conversion is always submitted");
            let output = final_submission
                .wait()
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
            // All earlier command buffers were submitted to this processor's
            // serial queue; completion of the final stage also retires them.
            drop(submissions);
            output
                .into_video_frame()
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?
        } else {
            frame.clone()
        };
        self.encoder
            .encode(&input)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        self.latest_processed_frame = Some(input.clone());
        Ok(())
    }

    fn try_next_packet(&self) -> Option<EncodedVideoPacket> {
        self.encoder.try_next_packet()
    }

    fn finish(&mut self) -> Result<(), VideoIoError> {
        self.encoder
            .finish()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn set_video_processor(
        &mut self,
        processor: Option<Box<dyn superiorteams_media_core::processing::VideoProcessor>>,
    ) -> Result<(), VideoIoError> {
        self.video_processor = processor;
        Ok(())
    }
}

struct MacRealtimeDecoder(MacVideoDecoder);

impl RealtimeVideoDecoder for MacRealtimeDecoder {
    fn decode(&mut self, packet: &EncodedVideoPacket) -> Result<(), VideoIoError> {
        self.0
            .decode(packet)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn try_next_frame(&self) -> Option<VideoFrame> {
        self.0.try_next_frame()
    }

    fn finish(&mut self) -> Result<(), VideoIoError> {
        self.0.finish();
        Ok(())
    }
}

struct MacRealtimePreviewProcessor {
    importer: MacMetalFrameImporter,
    processor: MacMetalVideoProcessor,
    output_pool: Option<MacCoreVideoOutputPool>,
    dimensions: Option<(u32, u32)>,
    person_segmenter: Option<person_segmentation::MacPersonSegmenter>,
    human_framer: Option<human_framing::MacHumanFramer>,
    background_image: Option<metal::Texture>,
}

impl VideoPreviewProcessor for MacRealtimePreviewProcessor {
    fn set_background_image(
        &mut self,
        image: Option<Arc<VideoBackgroundImage>>,
    ) -> Result<(), VideoIoError> {
        self.background_image = image
            .map(|image| {
                self.processor
                    .upload_rgba_background(image.width, image.height, &image.rgba)
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))
            })
            .transpose()?;
        Ok(())
    }

    fn process_for_preview(
        &mut self,
        frame: &VideoFrame,
        settings: VideoProcessingSettings,
    ) -> Result<VideoPreviewFrame, VideoIoError> {
        let dimensions = (
            frame.metadata().format.width,
            frame.metadata().format.height,
        );
        if dimensions.0 == 0 || dimensions.1 == 0 {
            return Err(VideoIoError::InvalidRequest(
                "preview dimensions must be positive".into(),
            ));
        }
        if video_preview_pixels(dimensions.0, dimensions.1).is_none() {
            return Err(VideoIoError::InvalidRequest(format!(
                "preview dimensions {}x{} exceed the {MAX_VIDEO_PREVIEW_PIXELS} pixel preview limit",
                dimensions.0, dimensions.1
            )));
        }
        if settings == VideoProcessingSettings::default() && self.background_image.is_none() {
            return NativePlatformAdapters.copy_for_preview(frame);
        }
        if self.dimensions != Some(dimensions) {
            self.output_pool = Some(
                MacCoreVideoOutputPool::new_bgra(dimensions.0, dimensions.1, 3)
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
            );
            self.dimensions = Some(dimensions);
        }
        if settings.background_blur || self.background_image.is_some() {
            if self.person_segmenter.is_none() {
                self.person_segmenter = Some(
                    person_segmentation::MacPersonSegmenter::new()
                        .map_err(VideoIoError::Adapter)?,
                );
            }
        } else {
            self.person_segmenter = None;
        }
        if settings.auto_framing {
            if self.human_framer.is_none() {
                self.human_framer =
                    Some(human_framing::MacHumanFramer::new().map_err(VideoIoError::Adapter)?);
            }
        } else {
            self.human_framer = None;
        }
        self.processor.set_processing(
            settings.brightness,
            settings.soft_focus_strength,
            settings.background_blur,
        );
        let matte = if let Some(segmenter) = self.person_segmenter.as_mut() {
            segmenter
                .mask_for_frame(frame)
                .map_err(VideoIoError::Adapter)?
        } else {
            None
        };
        let crop = if let Some(framer) = self.human_framer.as_mut() {
            framer
                .crop_for_frame(frame)
                .map_err(VideoIoError::Adapter)?
        } else {
            None
        };
        let imported = self
            .importer
            .import_frame(frame)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        let conversion =
            MacMetalYuvConversion::resolve_colorimetry(frame.metadata().format.colorimetry);
        let output_pool = self
            .output_pool
            .as_ref()
            .expect("preview output pool is created for frame dimensions");
        let mut submissions = Vec::with_capacity(3);
        submissions.push(
            self.processor
                .submit_imported_to_core_video(imported, conversion.conversion, output_pool)
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
        );
        let mut processed = submissions[0]
            .output_video_frame()
            .ok_or_else(|| VideoIoError::Adapter("Metal conversion produced no frame".into()))?;
        if let Some(matte) = matte.as_ref() {
            let submission = if let Some(background) = self.background_image.as_ref() {
                self.processor.submit_background_replace_to_core_video(
                    &processed,
                    matte,
                    background,
                    output_pool,
                )
            } else {
                self.processor
                    .submit_background_blur_to_core_video(&processed, matte, output_pool)
            };
            let submission =
                submission.map_err(|error| VideoIoError::Adapter(error.to_string()))?;
            processed = submission.output_video_frame().ok_or_else(|| {
                VideoIoError::Adapter("Metal background effect produced no frame".into())
            })?;
            submissions.push(submission);
        }
        if let Some(crop) = crop {
            let submission = self
                .processor
                .submit_auto_frame_to_core_video(&processed, crop, output_pool)
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
            submissions.push(submission);
        }
        let final_submission = submissions
            .pop()
            .expect("the initial Metal conversion is always submitted");
        let output = final_submission
            .wait()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        drop(submissions);
        let processed = output
            .into_video_frame()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        NativePlatformAdapters.copy_for_preview(&processed)
    }
}

impl VideoIoPort for NativePlatformAdapters {
    fn discover_cameras(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError> {
        discover_cameras()
            .map(|cameras| {
                cameras
                    .into_iter()
                    .map(|camera| VideoSourceInfo {
                        id: camera.unique_id,
                        name: camera.name,
                        kind: VideoSourceKind::Camera,
                        width: camera.active_format.as_ref().map(|format| format.width),
                        height: camera.active_format.as_ref().map(|format| format.height),
                        available: camera.connected
                            && !camera.in_use_by_another_application
                            && !camera.suspended,
                    })
                    .collect()
            })
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn discover_screen_sources(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError> {
        let displays = crate::macos::discover_screen_displays()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?
            .into_iter()
            .map(|display| VideoSourceInfo {
                id: display.display_id.to_string(),
                name: format!("Display {}", display.display_id),
                kind: VideoSourceKind::Display,
                width: u32::try_from(display.width_pixels).ok(),
                height: u32::try_from(display.height_pixels).ok(),
                available: true,
            });
        let windows = crate::macos::discover_screen_windows()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?
            .into_iter()
            .filter(|window| window.on_screen)
            .map(|window| VideoSourceInfo {
                id: window.window_id.to_string(),
                name: window
                    .title
                    .filter(|title| !title.trim().is_empty())
                    .or(window.application_name)
                    .unwrap_or_else(|| format!("Window {}", window.window_id)),
                kind: VideoSourceKind::Window,
                width: u32::try_from(window.width_pixels).ok(),
                height: u32::try_from(window.height_pixels).ok(),
                available: window.active,
            });
        Ok(displays.chain(windows).collect())
    }

    fn start_capture(
        &self,
        request: VideoCaptureRequest,
    ) -> Result<Box<dyn VideoCaptureSession>, VideoIoError> {
        if request.queue_capacity == 0 || request.frames_per_second == 0 {
            return Err(VideoIoError::InvalidRequest(
                "queue capacity and frame rate must be positive".into(),
            ));
        }
        let capture = match request.source {
            VideoSourceId::DefaultCamera => MacRealtimeCapture::Camera(
                MacCameraCapture::start_default_at_frame_rate(
                    request.queue_capacity,
                    request.frames_per_second,
                )
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
            ),
            VideoSourceId::Camera(id) if !id.trim().is_empty() => MacRealtimeCapture::Camera(
                MacCameraCapture::start_with_unique_id_at_frame_rate(
                    id,
                    request.queue_capacity,
                    request.frames_per_second,
                )
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
            ),
            VideoSourceId::Camera(_) => {
                return Err(VideoIoError::InvalidRequest("camera id is empty".into()));
            }
            VideoSourceId::Display(display_id) => {
                let displays = crate::macos::discover_screen_displays()
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
                let index = displays
                    .iter()
                    .position(|display| display.display_id == display_id)
                    .ok_or_else(|| {
                        VideoIoError::InvalidRequest(format!(
                            "display {display_id} disappeared; refresh the source list"
                        ))
                    })?;
                let config =
                    MacScreenCaptureConfig::new(request.queue_capacity, request.frames_per_second)
                        .map_err(|error| VideoIoError::InvalidRequest(error.to_string()))?;
                MacRealtimeCapture::Screen(
                    MacScreenCapture::start_display(index, config)
                        .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
                )
            }
            VideoSourceId::Window(window_id) => {
                crate::macos::discover_screen_windows()
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?
                    .into_iter()
                    .find(|window| window.window_id == window_id && window.on_screen)
                    .ok_or_else(|| {
                        VideoIoError::InvalidRequest(format!(
                            "window {window_id} is no longer capturable"
                        ))
                    })?;
                let config =
                    MacScreenCaptureConfig::new(request.queue_capacity, request.frames_per_second)
                        .map_err(|error| VideoIoError::InvalidRequest(error.to_string()))?;
                MacRealtimeCapture::Screen(
                    MacScreenCapture::start_window(window_id, config)
                        .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
                )
            }
        };
        let camera_frame_interval_ns =
            matches!(&capture, MacRealtimeCapture::Camera(_)).then(|| {
                1_000_000_000_u64
                    .saturating_div(u64::from(request.frames_per_second))
                    .max(1)
            });
        Ok(Box::new(MacRealtimeCaptureSession {
            capture,
            camera_frame_interval_ns,
            last_delivered_camera_timestamp_ns: None,
        }))
    }

    fn copy_for_preview(
        &self,
        frame: &VideoFrame,
    ) -> Result<superiorteams_media_application::ports::video_io::VideoPreviewFrame, VideoIoError>
    {
        let resource = frame
            .native_resource()
            .and_then(|resource| {
                resource
                    .as_any()
                    .downcast_ref::<crate::macos::MacCoreVideoPixelBuffer>()
            })
            .ok_or_else(|| {
                VideoIoError::Unavailable("preview conversion for non-Core-Video frames")
            })?;
        resource.copy_for_preview(frame)
    }

    fn open_preview_processor(&self) -> Result<Box<dyn VideoPreviewProcessor>, VideoIoError> {
        Ok(Box::new(MacRealtimePreviewProcessor {
            importer: MacMetalFrameImporter::new()
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
            processor: MacMetalVideoProcessor::new()
                .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
            output_pool: None,
            dimensions: None,
            person_segmenter: None,
            human_framer: None,
            background_image: None,
        }))
    }

    fn open_encoder(
        &self,
        config: VideoEncoderConfig,
        first_frame: &VideoFrame,
        packet_queue_capacity: usize,
        max_packet_bytes: usize,
    ) -> Result<Box<dyn RealtimeVideoEncoder>, VideoIoError> {
        let request = MacVideoEncoderRequest {
            config,
            packet_queue_capacity,
            max_packet_bytes,
        };
        let (request, route) = request
            .negotiate_native_input(first_frame)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        let encoder = MacVideoEncoder::new(
            request.config,
            request.packet_queue_capacity,
            request.max_packet_bytes,
        )
        .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        let metal_bgra = match route {
            MacVideoEncoderInputRoute::Direct => None,
            MacVideoEncoderInputRoute::MetalBgraRequested => Some(MetalBgraEncoderInput {
                importer: MacMetalFrameImporter::new()
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
                processor: MacMetalVideoProcessor::new()
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
                output_pool: encoder
                    .core_video_output_pool(packet_queue_capacity.saturating_add(2).clamp(2, 16))
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
                effect_only: false,
                person_segmenter: None,
                human_framer: None,
            }),
        };
        Ok(Box::new(MacRealtimeEncoder {
            encoder,
            metal_bgra,
            background_blur: false,
            processing: VideoProcessingSettings::default(),
            processing_notice: None,
            background_effect_failure_reported: false,
            background_effect_retry_after: None,
            latest_processed_frame: None,
            background_image: None,
            video_processor: None,
        }))
    }

    fn open_decoder(
        &self,
        stream_config: Arc<EncodedVideoStreamConfig>,
        acceleration: HardwareAccelerationPolicy,
        frame_queue_capacity: usize,
    ) -> Result<Box<dyn RealtimeVideoDecoder>, VideoIoError> {
        MacVideoDecoder::new_with_output_pixel_format(
            stream_config,
            acceleration,
            frame_queue_capacity,
            Some(crate::MacVideoDecoderOutputPixelFormat::Bgra),
        )
        .map(|decoder| Box::new(MacRealtimeDecoder(decoder)) as Box<dyn RealtimeVideoDecoder>)
        .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }
}

impl GpuVideoPort for NativePlatformAdapters {
    type Importer = MacMetalFrameImporter;
    type Processor = MacMetalVideoProcessor;
    type ImportError = MacMetalFrameImportError;
    type ProcessorError = MacMetalVideoProcessError;

    fn open_frame_importer(&self) -> Result<Self::Importer, Self::ImportError> {
        MacMetalFrameImporter::new()
    }

    fn open_video_processor(&self) -> Result<Self::Processor, Self::ProcessorError> {
        MacMetalVideoProcessor::new()
    }
}

impl NativeFrameImportPort for MacMetalFrameImporter {
    type ImportedFrame = ImportedMetalFrame;
    type Error = MacMetalFrameImportError;

    fn import_native_frame(&self, frame: &VideoFrame) -> Result<Self::ImportedFrame, Self::Error> {
        self.import_frame(frame)
    }
}

/// Existing NV12-to-BGRA compute path used by capture diagnostics.
impl VideoProcessingPort<(ImportedMetalFrame, MacMetalYuvConversion)> for MacMetalVideoProcessor {
    type Submission = MacMetalVideoSubmission;
    type Error = MacMetalVideoProcessError;

    fn submit_video_processing(
        &self,
        (frame, conversion): (ImportedMetalFrame, MacMetalYuvConversion),
    ) -> Result<Self::Submission, Self::Error> {
        self.submit_imported_nv12_to_bgra(frame, conversion)
    }
}

/// Request for Metal compute whose destination must remain a Core Video frame
/// that can be passed directly into VideoToolbox.
pub struct MacMetalCoreVideoOutputRequest {
    pub frame: ImportedMetalFrame,
    pub conversion: MacMetalYuvConversion,
    pub output_pool: Rc<MacCoreVideoOutputPool>,
}

impl VideoProcessingPort<MacMetalCoreVideoOutputRequest> for MacMetalVideoProcessor {
    type Submission = MacMetalVideoSubmission;
    type Error = MacMetalVideoProcessError;

    fn submit_video_processing(
        &self,
        request: MacMetalCoreVideoOutputRequest,
    ) -> Result<Self::Submission, Self::Error> {
        self.submit_imported_to_core_video(request.frame, request.conversion, &request.output_pool)
    }
}

impl VideoCompositorPort for MacMetalVideoProcessor {
    type Tile = MacMetalCompositionTile;
    type Submission = MacMetalCompositionSubmission;
    type Error = MacMetalVideoProcessError;

    fn compose_video(
        &self,
        width: u32,
        height: u32,
        tiles: Vec<Self::Tile>,
    ) -> Result<Self::Submission, Self::Error> {
        self.submit_video_composition(width, height, tiles)
    }
}

impl VideoPresentationPort for MacMetalVideoProcessor {
    type Frame = ImportedMetalFrame;
    type Surface = MacMetalDrawable;
    type Options = MacMetalYuvConversion;
    type Submission = MacMetalPresentationSubmission;
    type Error = MacMetalVideoProcessError;

    fn submit_presentation(
        &self,
        frame: Self::Frame,
        surface: Self::Surface,
        options: Self::Options,
    ) -> Result<Self::Submission, Self::Error> {
        self.submit_imported_nv12_to_drawable(frame, surface, options)
    }
}

fn core_audio_endpoint_id(id: &str) -> Option<u32> {
    id.strip_prefix("coreaudio:")?.parse().ok()
}

impl DeviceInventoryPort<AudioEndpoints> for NativePlatformAdapters {
    type Output = Vec<AudioEndpoint>;
    type Error = superiorteams_media_application::ports::audio::AudioCheckError;

    fn discover_devices(&self, _: AudioEndpoints) -> Result<Self::Output, Self::Error> {
        discover_audio_devices()
            .map(|devices| {
                devices
                    .into_iter()
                    .map(|device| AudioEndpoint {
                        id: format!("coreaudio:{}", device.device_id),
                        name: device.name,
                        direction: match device.direction {
                            MacAudioDirection::Input => AudioDirection::Input,
                            MacAudioDirection::Output => AudioDirection::Output,
                        },
                        is_default: device.is_default,
                    })
                    .collect()
            })
            .map_err(Self::Error::Backend)
    }
}

impl DeviceInventoryPort<CameraAccess> for NativePlatformAdapters {
    type Output = Vec<MacCameraDeviceInfo>;
    type Error = MacCameraCaptureError;

    fn discover_devices(&self, _: CameraAccess) -> Result<Self::Output, Self::Error> {
        discover_cameras()
    }
}

impl PermissionPort<CameraAccess> for NativePlatformAdapters {
    type Decision = Receiver<bool>;
    type Error = MacCameraCaptureError;

    fn request_permission(&self, _: CameraAccess) -> Result<Self::Decision, Self::Error> {
        request_camera_access()
    }
}

impl PermissionPort<MicrophoneAccess> for NativePlatformAdapters {
    type Decision = Receiver<bool>;
    type Error = MacAudioCaptureError;

    fn request_permission(&self, _: MicrophoneAccess) -> Result<Self::Decision, Self::Error> {
        request_microphone_access()
    }
}

fn preview_to_bgra_bytes(
    preview: &superiorteams_media_application::ports::video_io::VideoPreviewFrame,
) -> Result<Vec<u8>, VideoIoError> {
    use superiorteams_media_application::ports::video_io::VideoPreviewPixelFormat;
    match preview.format {
        VideoPreviewPixelFormat::Bgra8 => Ok(preview.pixels.clone()),
        VideoPreviewPixelFormat::I420 => {
            let w = preview.width as usize;
            let h = preview.height as usize;
            let y_len = w * h;
            let uv_w = preview.chroma_width as usize;
            let uv_h = preview.chroma_height as usize;
            let u_len = uv_w * uv_h;
            if preview.pixels.len() < y_len + u_len * 2 {
                return Err(VideoIoError::Adapter("truncated I420 preview frame".into()));
            }
            let y_plane = &preview.pixels[..y_len];
            let u_plane = &preview.pixels[y_len..y_len + u_len];
            let v_plane = &preview.pixels[y_len + u_len..y_len + u_len * 2];
            let mut bgra = vec![0u8; y_len * 4];
            for row in 0..h {
                for col in 0..w {
                    let y = y_plane[row * w + col] as f32 - 16.0;
                    let u = u_plane[(row / 2) * uv_w + (col / 2)] as f32 - 128.0;
                    let v = v_plane[(row / 2) * uv_w + (col / 2)] as f32 - 128.0;
                    let r = (1.164_f32 * y + 1.596_f32 * v).round().clamp(0.0, 255.0) as u8;
                    let g = (1.164_f32 * y - 0.392_f32 * u - 0.813_f32 * v)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    let b = (1.164_f32 * y + 2.017_f32 * u).round().clamp(0.0, 255.0) as u8;
                    let off = (row * w + col) * 4;
                    bgra[off] = b;
                    bgra[off + 1] = g;
                    bgra[off + 2] = r;
                    bgra[off + 3] = 255;
                }
            }
            Ok(bgra)
        }
    }
}

fn bgra_bytes_to_core_video_frame(
    bgra: &[u8],
    width: usize,
    height: usize,
    sequence: u64,
    timestamp_ns: u64,
) -> Result<VideoFrame, VideoIoError> {
    use objc2_core_foundation::{
        CFBoolean, CFDictionary, CFMutableDictionary, CFRetained, CFString, CFType,
    };
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress,
        CVPixelBufferGetBytesPerRow, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
        kCVPixelBufferMetalCompatibilityKey, kCVPixelFormatType_32BGRA, kCVReturnSuccess,
    };
    use std::ptr::{self, NonNull};

    let mut raw_pb: *mut CVPixelBuffer = ptr::null_mut();
    let iosurface_properties = CFDictionary::<CFString, CFType>::empty();
    let attributes = CFMutableDictionary::<CFString, CFType>::with_capacity(2);
    // SAFETY: Core Video accepts these CF-compatible IOSurface and Metal
    // compatibility attributes for a BGRA pixel buffer.
    unsafe {
        attributes.set(kCVPixelBufferIOSurfacePropertiesKey, &iosurface_properties);
        attributes.set(kCVPixelBufferMetalCompatibilityKey, CFBoolean::new(true));
    }
    let attributes = unsafe { CFRetained::cast_unchecked::<CFDictionary>(attributes) };
    // SAFETY: Valid out-pointer, attributes, and standard BGRA8 dimensions.
    let status = unsafe {
        CVPixelBufferCreate(
            None,
            width,
            height,
            kCVPixelFormatType_32BGRA,
            Some(&attributes),
            NonNull::from(&mut raw_pb),
        )
    };
    if status != kCVReturnSuccess || raw_pb.is_null() {
        return Err(VideoIoError::Adapter(format!(
            "CVPixelBufferCreate failed with status {status}"
        )));
    }
    // SAFETY: `CVPixelBufferCreate` returned a +1 retained pixel buffer.
    let pixel_buffer = unsafe { CFRetained::from_raw(NonNull::new_unchecked(raw_pb)) };
    let lock = unsafe { CVPixelBufferLockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags(0)) };
    if lock != kCVReturnSuccess {
        return Err(VideoIoError::Adapter(format!(
            "CVPixelBufferLockBaseAddress failed with status {lock}"
        )));
    }
    let base = CVPixelBufferGetBaseAddress(&pixel_buffer) as *mut u8;
    let dst_stride = CVPixelBufferGetBytesPerRow(&pixel_buffer);
    let row_bytes = width * 4;
    if !base.is_null() && dst_stride >= row_bytes && bgra.len() >= row_bytes * height {
        for y in 0..height {
            // SAFETY: Locked buffer holds `height * dst_stride` bytes.
            let dst_row =
                unsafe { std::slice::from_raw_parts_mut(base.add(y * dst_stride), row_bytes) };
            dst_row.copy_from_slice(&bgra[y * row_bytes..(y + 1) * row_bytes]);
        }
    }
    unsafe {
        CVPixelBufferUnlockBaseAddress(&pixel_buffer, CVPixelBufferLockFlags(0));
    }
    crate::macos::wrap_core_video_pixel_buffer(
        pixel_buffer,
        "external-video-processor-output",
        "macos-video-processor",
        sequence,
        timestamp_ns,
    )
    .map_err(|error| VideoIoError::Adapter(format!("failed to wrap processed frame: {error:?}")))
}
