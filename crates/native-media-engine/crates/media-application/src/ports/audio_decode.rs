use std::path::Path;

use superiorteams_media_core::audio::{AacAudioDecoderConfig, AudioFormat, AudioStreamInfo};

/// Progressive, bounded-memory decoder for audio container/codec files.
///
/// Implementations retain only the open file, demuxer/decoder state, and at most
/// one decoded packet of PCM staging storage.
pub trait StreamingAudioDecoder: Send {
    fn info(&self) -> AudioStreamInfo;

    /// Decode and write interleaved `f32` PCM samples into `output`, returning
    /// the number of samples written (`0` on EOF).
    fn read_interleaved(&mut self, output: &mut [f32]) -> Result<usize, String>;

    /// Reposition the demuxer and reset codec state to `position_ms`, returning
    /// the landed position in milliseconds.
    fn seek_ms(&mut self, position_ms: u64) -> Result<u64, String>;
}

/// Progressive single-packet AAC decoder without full-track packet or sample
/// accumulation.
pub trait StreamingPacketAudioDecoder: Send {
    fn format(&self) -> AudioFormat;

    /// Decode one encoded packet into internal single-packet staging storage.
    fn decode_packet(
        &mut self,
        timestamp: u64,
        duration: u64,
        bytes: &[u8],
    ) -> Result<&[f32], String>;

    /// Reset decoder state after a container seek.
    fn reset(&mut self);
}

/// Owns audio file demuxing and codec decoding behind the native media engine.
pub trait AudioDecodePort {
    fn open_file_decoder(&self, path: &Path) -> Result<Box<dyn StreamingAudioDecoder>, String>;

    fn open_aac_packet_decoder(
        &self,
        config: &AacAudioDecoderConfig,
    ) -> Result<Box<dyn StreamingPacketAudioDecoder>, String>;
}
