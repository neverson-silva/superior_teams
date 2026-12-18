use crate::ports::{
    camera_video::VideoSourceCapturePort,
    gpu_video::{
        GpuVideoPort, NativeFrameImportPort, NativeFrameProcessingPort, VideoCompositorPort,
        VideoPresentationPort, VideoProcessingPort,
    },
    video_codec::{
        VideoDecoderPort, VideoDecoderSessionPort, VideoEncoderFramePoolPort, VideoEncoderPort,
        VideoEncoderSessionPort,
    },
};
use superiorteams_media_core::frame::VideoFrame;

/// Groups existing video-source diagnostics, GPU operations and codecs. The
/// associated native resources remain statically typed and owned by adapters.
#[derive(Clone, Copy, Debug)]
pub struct VideoService<S, G, E, D> {
    source_capture: S,
    gpu: G,
    encoder: E,
    decoder: D,
}

impl<S, G, E, D> VideoService<S, G, E, D> {
    pub fn new(source_capture: S, gpu: G, encoder: E, decoder: D) -> Self {
        Self {
            source_capture,
            gpu,
            encoder,
            decoder,
        }
    }

    pub fn capture_source<R>(&self, request: R) -> Result<S::Output, S::Error>
    where
        S: VideoSourceCapturePort<R>,
    {
        self.source_capture.capture_video_source(request)
    }

    pub fn open_frame_importer(&self) -> Result<G::Importer, G::ImportError>
    where
        G: GpuVideoPort,
    {
        self.gpu.open_frame_importer()
    }

    pub fn open_processor(&self) -> Result<G::Processor, G::ProcessorError>
    where
        G: GpuVideoPort,
    {
        self.gpu.open_video_processor()
    }

    pub fn import_native_frame<I>(
        &self,
        importer: &I,
        frame: &VideoFrame,
    ) -> Result<I::ImportedFrame, I::Error>
    where
        I: NativeFrameImportPort,
    {
        importer.import_native_frame(frame)
    }

    pub fn submit_native_processing<P>(
        &self,
        processor: &P,
        frame: &VideoFrame,
    ) -> Result<P::Submission, P::Error>
    where
        P: NativeFrameProcessingPort,
    {
        processor.submit_native_frame_processing(frame)
    }

    pub fn submit_processing<P, R>(
        &self,
        processor: &P,
        request: R,
    ) -> Result<P::Submission, P::Error>
    where
        P: VideoProcessingPort<R>,
    {
        processor.submit_video_processing(request)
    }

    pub fn compose<P>(
        &self,
        processor: &P,
        width: u32,
        height: u32,
        tiles: Vec<P::Tile>,
    ) -> Result<P::Submission, P::Error>
    where
        P: VideoCompositorPort,
    {
        processor.compose_video(width, height, tiles)
    }

    pub fn present<P>(
        &self,
        processor: &P,
        frame: P::Frame,
        surface: P::Surface,
        options: P::Options,
    ) -> Result<P::Submission, P::Error>
    where
        P: VideoPresentationPort,
    {
        processor.submit_presentation(frame, surface, options)
    }

    pub fn open_encoder(&self, request: E::Request) -> Result<E::Session, E::Error>
    where
        E: VideoEncoderPort,
    {
        self.encoder.open_video_encoder(request)
    }

    pub fn open_decoder(&self, request: D::Request) -> Result<D::Session, D::Error>
    where
        D: VideoDecoderPort,
    {
        self.decoder.open_video_decoder(request)
    }

    pub fn submit_encoder_frame<EncoderSession>(
        &self,
        encoder: &mut EncoderSession,
        frame: &VideoFrame,
    ) -> Result<(), EncoderSession::Error>
    where
        EncoderSession: VideoEncoderSessionPort,
    {
        encoder.submit_video_frame(frame)
    }

    pub fn try_next_encoded_packet<EncoderSession>(
        &self,
        encoder: &EncoderSession,
    ) -> Option<EncoderSession::Packet>
    where
        EncoderSession: VideoEncoderSessionPort,
    {
        encoder.try_next_encoded_packet()
    }

    pub fn finish_encoder<EncoderSession>(
        &self,
        encoder: &mut EncoderSession,
    ) -> Result<(), EncoderSession::Error>
    where
        EncoderSession: VideoEncoderSessionPort,
    {
        encoder.finish_encoding()
    }

    pub fn create_encoder_frame_pool<EncoderSession>(
        &self,
        encoder: &EncoderSession,
        maximum_buffers: usize,
    ) -> Result<EncoderSession::Pool, EncoderSession::Error>
    where
        EncoderSession: VideoEncoderFramePoolPort,
    {
        encoder.create_video_encoder_frame_pool(maximum_buffers)
    }

    pub fn submit_decoder_packet<DecoderSession>(
        &self,
        decoder: &mut DecoderSession,
        packet: &DecoderSession::Packet,
    ) -> Result<(), DecoderSession::Error>
    where
        DecoderSession: VideoDecoderSessionPort,
    {
        decoder.submit_encoded_packet(packet)
    }

    pub fn try_next_decoded_frame<DecoderSession>(
        &self,
        decoder: &DecoderSession,
    ) -> Option<VideoFrame>
    where
        DecoderSession: VideoDecoderSessionPort,
    {
        decoder.try_next_decoded_frame()
    }

    pub fn finish_decoder<DecoderSession>(
        &self,
        decoder: &mut DecoderSession,
    ) -> Result<(), DecoderSession::Error>
    where
        DecoderSession: VideoDecoderSessionPort,
    {
        decoder.finish_decoding()
    }
}
