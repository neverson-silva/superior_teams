use std::time::Duration;

use superiorteams_media_application::ports::{
    camera_video::{CameraCapturePort, CameraCaptureSessionPort, VideoFrameCaptureSessionPort},
    screen_sharing::{ScreenCapturePort, ScreenCaptureSessionPort},
    session::ManagedMediaSessionPort,
    video_codec::{VideoDecoderPort, VideoEncoderPort},
};
use superiorteams_media_core::frame::VideoFrame;

use super::NativePlatformAdapters;
use crate::{
    MediaFoundationCameraCapture, MediaFoundationCameraCaptureConfig,
    MediaFoundationCameraCaptureError, MediaFoundationCameraCaptureMetrics,
    MediaFoundationCodecConfig, MediaFoundationCodecDirection, MediaFoundationCodecError,
    MediaFoundationCodecSession, MediaFoundationD3dDeviceManager, WindowsGraphicsCaptureConfig,
    WindowsGraphicsCaptureError, WindowsGraphicsCaptureMetrics, WindowsGraphicsCaptureSession,
    WindowsGraphicsCaptureTarget,
};

impl CameraCapturePort for NativePlatformAdapters {
    type Request = MediaFoundationCameraCaptureConfig;
    type Session = MediaFoundationCameraCapture;
    type Error = MediaFoundationCameraCaptureError;

    fn start_camera(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        MediaFoundationCameraCapture::start(request)
    }
}

impl ManagedMediaSessionPort for MediaFoundationCameraCapture {
    type Metrics = MediaFoundationCameraCaptureMetrics;
    type Error = MediaFoundationCameraCaptureError;

    fn metrics(&self) -> Self::Metrics {
        MediaFoundationCameraCapture::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        MediaFoundationCameraCapture::stop(self)
    }
}

impl VideoFrameCaptureSessionPort for MediaFoundationCameraCapture {
    fn try_next_frame(&self) -> Option<VideoFrame> {
        MediaFoundationCameraCapture::try_next_frame(self)
    }
}

impl CameraCaptureSessionPort for MediaFoundationCameraCapture {}

impl ScreenCapturePort for NativePlatformAdapters {
    type Request = (WindowsGraphicsCaptureTarget, WindowsGraphicsCaptureConfig);
    type Session = WindowsGraphicsCaptureSession;
    type Error = WindowsGraphicsCaptureError;

    fn start_screen_capture(
        &self,
        (target, config): Self::Request,
    ) -> Result<Self::Session, Self::Error> {
        WindowsGraphicsCaptureSession::start(target, config)
    }
}

impl ManagedMediaSessionPort for WindowsGraphicsCaptureSession {
    type Metrics = WindowsGraphicsCaptureMetrics;
    type Error = WindowsGraphicsCaptureError;

    fn metrics(&self) -> Self::Metrics {
        WindowsGraphicsCaptureSession::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        WindowsGraphicsCaptureSession::stop(self)
    }
}

impl ScreenCaptureSessionPort for WindowsGraphicsCaptureSession {
    type Source = WindowsGraphicsCaptureTarget;

    fn source(&self) -> &Self::Source {
        self.target()
    }

    fn try_next_screen_frame(&mut self) -> Result<Option<VideoFrame>, Self::Error> {
        self.next_frame(Duration::ZERO)
    }
}

impl VideoEncoderPort for NativePlatformAdapters {
    type Request = (
        MediaFoundationCodecConfig,
        Option<MediaFoundationD3dDeviceManager>,
    );
    type Session = MediaFoundationCodecSession;
    type Error = MediaFoundationCodecError;

    fn open_video_encoder(
        &self,
        (mut config, manager): Self::Request,
    ) -> Result<Self::Session, Self::Error> {
        config.direction = MediaFoundationCodecDirection::Encode;
        MediaFoundationCodecSession::start(config, manager)
    }
}

impl VideoDecoderPort for NativePlatformAdapters {
    type Request = (
        MediaFoundationCodecConfig,
        Option<MediaFoundationD3dDeviceManager>,
    );
    type Session = MediaFoundationCodecSession;
    type Error = MediaFoundationCodecError;

    fn open_video_decoder(
        &self,
        (mut config, manager): Self::Request,
    ) -> Result<Self::Session, Self::Error> {
        config.direction = MediaFoundationCodecDirection::Decode;
        MediaFoundationCodecSession::start(config, manager)
    }
}
