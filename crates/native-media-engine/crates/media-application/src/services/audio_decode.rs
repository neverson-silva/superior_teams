use std::path::Path;

use superiorteams_media_core::audio::AacAudioDecoderConfig;

use crate::ports::audio_decode::{
    AudioDecodePort, StreamingAudioDecoder, StreamingPacketAudioDecoder,
};

/// Coordinates progressive native audio-file and encoded-packet decoding.
#[derive(Clone, Copy, Debug)]
pub struct AudioDecodeService<A> {
    adapter: A,
}

impl<A> AudioDecodeService<A> {
    pub fn new(adapter: A) -> Self {
        Self { adapter }
    }
}

impl<A: AudioDecodePort> AudioDecodeService<A> {
    pub fn open_file_decoder(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<Box<dyn StreamingAudioDecoder>, String> {
        self.adapter.open_file_decoder(path.as_ref())
    }

    pub fn open_aac_packet_decoder(
        &self,
        config: &AacAudioDecoderConfig,
    ) -> Result<Box<dyn StreamingPacketAudioDecoder>, String> {
        self.adapter.open_aac_packet_decoder(config)
    }
}
