use crate::macos::MacCoreVideoOutputPool;
use crate::{
    ImportedMetalFrame, MacMetalCompositionSubmission, MacMetalCompositionTile, MacMetalDrawable,
    MacMetalFrameImportError, MacMetalFrameImporter, MacMetalPresentationSubmission,
    MacMetalVideoProcessError, MacMetalVideoProcessor, MacMetalVideoSubmission,
    MacMetalYuvConversion,
};
use crate::{
    MacCameraDeviceInfo, discover_cameras, request_camera_access, request_microphone_access,
};
use std::sync::mpsc::Receiver;
use std::{rc::Rc, sync::Arc};
use superiorteams_media_application::ports::foundation::{
    CameraAccess, DeviceInventoryPort, MicrophoneAccess, PermissionPort,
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
    AudioPlaybackPort, BufferedAudioPlaybackSessionPort,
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
        MacAudioCapture::start_default(request)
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
        MacAudioPlayback::start_default(request)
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
        if actual != expected {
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
