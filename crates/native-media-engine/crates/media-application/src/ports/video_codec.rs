//! Codec allocation is a control-plane operation. Associated types keep
//! native packet and surface conventions available to each backend.

use superiorteams_media_core::frame::VideoFrame;

pub trait VideoEncoderPort {
    type Request;
    type Session;
    type Error;

    fn open_video_encoder(&self, request: Self::Request) -> Result<Self::Session, Self::Error>;
}

pub trait VideoDecoderPort {
    type Request;
    type Session;
    type Error;

    fn open_video_decoder(&self, request: Self::Request) -> Result<Self::Session, Self::Error>;
}

/// Data-plane operations for an opened encoder. The adapter owns frame
/// submission, output retention, and codec-specific backpressure behavior.
pub trait VideoEncoderSessionPort {
    type Packet;
    type Error;

    fn submit_video_frame(&mut self, frame: &VideoFrame) -> Result<(), Self::Error>;
    fn try_next_encoded_packet(&self) -> Option<Self::Packet>;
    fn finish_encoding(&mut self) -> Result<(), Self::Error>;
}

/// Data-plane operations for an opened decoder. Encoded input may be a core
/// packet or a platform-owned type with a compatible implementation.
pub trait VideoDecoderSessionPort {
    type Packet;
    type Error;

    fn submit_encoded_packet(&mut self, packet: &Self::Packet) -> Result<(), Self::Error>;
    fn try_next_decoded_frame(&self) -> Option<VideoFrame>;
    fn finish_decoding(&mut self) -> Result<(), Self::Error>;
}

/// Optional zero-copy source pool owned by the encoder backend. It lets a GPU
/// producer write into the encoder's preferred native buffers.
pub trait VideoEncoderFramePoolPort {
    type Pool;
    type Error;

    fn create_video_encoder_frame_pool(
        &self,
        maximum_buffers: usize,
    ) -> Result<Self::Pool, Self::Error>;
}
