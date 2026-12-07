//! GPU ports keep ownership with the native importer, submission and surface.

use superiorteams_media_core::frame::VideoFrame;

pub trait GpuVideoPort {
    type Importer: NativeFrameImportPort;
    type Processor;
    type ImportError;
    type ProcessorError;

    fn open_frame_importer(&self) -> Result<Self::Importer, Self::ImportError>;
    fn open_video_processor(&self) -> Result<Self::Processor, Self::ProcessorError>;
}

pub trait NativeFrameImportPort {
    type ImportedFrame;
    type Error;

    fn import_native_frame(&self, frame: &VideoFrame) -> Result<Self::ImportedFrame, Self::Error>;
}

/// Processes a frame from its native backing without first mapping its pixels
/// into application memory. Adapters may reject unsupported format/modifier
/// pairs so the caller can choose an explicitly measured CPU-backed path.
pub trait NativeFrameProcessingPort {
    type Submission;
    type Error;

    fn submit_native_frame_processing(
        &self,
        frame: &VideoFrame,
    ) -> Result<Self::Submission, Self::Error>;
}

pub trait VideoProcessingPort<R> {
    type Submission;
    type Error;

    fn submit_video_processing(&self, request: R) -> Result<Self::Submission, Self::Error>;
}

pub trait VideoCompositorPort {
    type Tile;
    type Submission;
    type Error;

    fn compose_video(
        &self,
        width: u32,
        height: u32,
        tiles: Vec<Self::Tile>,
    ) -> Result<Self::Submission, Self::Error>;
}

pub trait VideoPresentationPort {
    type Frame;
    type Surface;
    type Options;
    type Submission;
    type Error;

    fn submit_presentation(
        &self,
        frame: Self::Frame,
        surface: Self::Surface,
        options: Self::Options,
    ) -> Result<Self::Submission, Self::Error>;
}
