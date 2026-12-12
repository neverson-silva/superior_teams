use std::sync::{Arc, mpsc::Receiver};

use ruopus::{Application, OpusDecoder, OpusEncoder};
use sonora_agc2::vad_wrapper::VoiceActivityDetectorWrapper;
use superiorteams_media_application::ports::{
    audio::{AudioPlaybackPort, MicrophoneCapturePort},
    call_audio::{
        CallAudioError, CallAudioPort, MAX_OPUS_CALL_BYTES, OPUS_CALL_FRAME_SAMPLES, OPUS_CLOCK_HZ,
        VoiceCapture, VoicePacket, VoicePlayback, VoiceProcessingSettings,
    },
};
use superiorteams_media_core::{
    audio::{AudioBlock, AudioFormat, AudioFormatConverter},
    processing::{AudioProcessor, AudioRenderReferenceSink},
};

use super::{
    NativePlatformAdapters, core_audio_endpoint_id, noise_suppression::VoiceNoiseSuppressor,
};
use crate::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError, MacAudioPlayback,
    MacAudioPlaybackBufferUnavailable, MacAudioPlaybackConfig, MacAudioPlaybackSubmitError,
    request_microphone_access,
};

const FRAME_SAMPLES: usize = OPUS_CALL_FRAME_SAMPLES as usize;
const VAD_FRAME_SAMPLES: usize = (OPUS_CLOCK_HZ / 100) as usize;
const VAD_SPEECH_PROBABILITY_THRESHOLD: f32 = 0.5;
const MAX_DECODE_FRAMES: usize = 5760;
const MAX_CAPTURE_CONVERSION: usize = 65_536;

struct CoreAudioVoiceCapture {
    device: VoiceInput,
    encoder: OpusEncoder,
    converter: AudioFormatConverter,
    noise_suppressor: VoiceNoiseSuppressor,
    pcm: Vec<f32>,
    position: usize,
    end: usize,
    previous_sequence: Option<u64>,
    next_timestamp: u32,
    rate_remainder: u64,
    voice_activity_detector: VoiceActivityDetectorWrapper,
    system_device: Option<crate::MacSystemAudioCapture>,
    system_converter: Option<AudioFormatConverter>,
    system_pcm: Vec<f32>,
    system_position: usize,
    system_end: usize,
    audio_processor: Option<Box<dyn AudioProcessor>>,
}

enum VoiceInput {
    Microphone(MacAudioCapture),
    System(crate::MacSystemAudioCapture),
}

impl VoiceInput {
    fn permission_revoked(&self) -> bool {
        match self {
            Self::Microphone(d) => d.metrics().permission_revoked,
            Self::System(d) => d.metrics().permission_revoked,
        }
    }
    fn try_next_block(&mut self) -> Option<crate::MacAudioBlock> {
        match self {
            Self::Microphone(d) => d.try_next_block(),
            Self::System(d) => d.try_next_block(),
        }
    }
}

struct CoreAudioVoicePlayback {
    device: MacAudioPlayback,
    decoder: OpusDecoder,
    converter: AudioFormatConverter,
    frames_per_submission: usize,
    render_reference_sink: Option<Arc<dyn AudioRenderReferenceSink>>,
    render_sequence: u64,
}

impl CallAudioPort for NativePlatformAdapters {
    fn request_voice_capture_access(&self) -> Result<Receiver<bool>, CallAudioError> {
        request_microphone_access().map_err(capture_error)
    }

    fn open_voice_capture(
        &self,
        device_id: Option<&str>,
        processing: VoiceProcessingSettings,
    ) -> Result<Box<dyn VoiceCapture>, CallAudioError> {
        let mut config = MacAudioCaptureConfig::default();
        if let Some(id) = device_id {
            config = config.with_device_id(endpoint(id)?);
        }
        let device = self.start_microphone(config).map_err(capture_error)?;
        let converter = AudioFormatConverter::new(device.format(), opus_format(1));
        let converted_max = converter
            .output_frames(config.maximum_frames_per_callback())
            .map_err(backend)?;
        if converted_max > MAX_CAPTURE_CONVERSION {
            return Err(backend(
                "microphone sample rate exceeds the voice conversion budget",
            ));
        }
        let mut encoder = OpusEncoder::new(1);
        encoder.set_application(Application::Voip);
        encoder.set_bitrate(Some(32_000));
        Ok(Box::new(CoreAudioVoiceCapture {
            device: VoiceInput::Microphone(device),
            encoder,
            converter,
            noise_suppressor: VoiceNoiseSuppressor::new(processing),
            pcm: vec![0.0; converted_max + FRAME_SAMPLES],
            position: 0,
            end: 0,
            previous_sequence: None,
            next_timestamp: 0,
            rate_remainder: 0,
            voice_activity_detector: VoiceActivityDetectorWrapper::new(
                sonora_simd::detect_backend(),
                OPUS_CLOCK_HZ as i32,
            ),
            system_device: None,
            system_converter: None,
            system_pcm: Vec::new(),
            system_position: 0,
            system_end: 0,
            audio_processor: None,
        }))
    }

    fn open_system_voice_capture(&self) -> Result<Box<dyn VoiceCapture>, CallAudioError> {
        let config = MacAudioCaptureConfig::default();
        let device = crate::MacSystemAudioCapture::start(config).map_err(backend)?;
        let converter = AudioFormatConverter::new(device.format(), opus_format(1));
        let converted_max = converter
            .output_frames(config.maximum_frames_per_callback())
            .map_err(backend)?;
        if converted_max > MAX_CAPTURE_CONVERSION {
            return Err(backend(
                "system audio sample rate exceeds the voice conversion budget",
            ));
        }
        let mut encoder = OpusEncoder::new(1);
        encoder.set_application(Application::Voip);
        encoder.set_bitrate(Some(64_000));
        Ok(Box::new(CoreAudioVoiceCapture {
            device: VoiceInput::System(device),
            encoder,
            converter,
            noise_suppressor: VoiceNoiseSuppressor::new(VoiceProcessingSettings {
                music_mode: true,
                ..VoiceProcessingSettings::default()
            }),
            pcm: vec![0.0; converted_max + FRAME_SAMPLES],
            position: 0,
            end: 0,
            previous_sequence: None,
            next_timestamp: 0,
            rate_remainder: 0,
            voice_activity_detector: VoiceActivityDetectorWrapper::new(
                sonora_simd::detect_backend(),
                OPUS_CLOCK_HZ as i32,
            ),
            system_device: None,
            system_converter: None,
            system_pcm: Vec::new(),
            system_position: 0,
            system_end: 0,
            audio_processor: None,
        }))
    }

    fn open_voice_playback(
        &self,
        device_id: Option<&str>,
    ) -> Result<Box<dyn VoicePlayback>, CallAudioError> {
        let mut config = MacAudioPlaybackConfig::default();
        if let Some(id) = device_id {
            config = config.with_device_id(endpoint(id)?);
        }
        let device = self.start_playback(config).map_err(backend)?;
        let converter = AudioFormatConverter::new(opus_format(2), device.format());
        let frames_per_submission = device.maximum_frames_per_buffer() * OPUS_CLOCK_HZ as usize
            / converter.target_format().sample_rate_hz() as usize;
        if frames_per_submission == 0 {
            return Err(backend("speaker buffer cannot fit decoded voice"));
        }
        Ok(Box::new(CoreAudioVoicePlayback {
            device,
            decoder: OpusDecoder::new(2),
            converter,
            frames_per_submission,
            render_reference_sink: None,
            render_sequence: 0,
        }))
    }
}

impl VoiceCapture for CoreAudioVoiceCapture {
    fn next_opus(&mut self) -> Result<Option<VoicePacket>, CallAudioError> {
        if self.device.permission_revoked() {
            return Err(CallAudioError::PermissionDenied);
        }
        if self.end - self.position < FRAME_SAMPLES {
            self.fill()?;
        }
        if self.end - self.position < FRAME_SAMPLES {
            return Ok(None);
        }

        let frame_end = self.position + FRAME_SAMPLES;
        // CoreAudio has already converted this to mono 48 kHz PCM. Score the
        // microphone-only frames before optional system-audio mixing so shared
        // computer sound cannot make the local participant appear to speak.
        let voice_detected = if matches!(&self.device, VoiceInput::Microphone(_)) {
            let mut speech_probability = 0.0_f32;
            for frame in self.pcm[self.position..frame_end].chunks_exact(VAD_FRAME_SAMPLES) {
                speech_probability =
                    speech_probability.max(self.voice_activity_detector.analyze(frame));
            }
            Some(
                speech_probability.is_finite()
                    && speech_probability >= VAD_SPEECH_PROBABILITY_THRESHOLD,
            )
        } else {
            None
        };
        self.mix_system_frame(self.position, frame_end)?;
        if let Some(processor) = self.audio_processor.as_mut() {
            let mut block = AudioBlock::new(
                self.next_timestamp as u64,
                0,
                opus_format(1),
                self.pcm[self.position..frame_end].to_vec(),
            )
            .map_err(backend)?;
            processor.process(&mut block).map_err(backend)?;
            self.pcm[self.position..frame_end].copy_from_slice(block.samples());
        } else {
            self.noise_suppressor
                .process(&mut self.pcm[self.position..frame_end]);
        }
        let pcm = &self.pcm[self.position..frame_end];
        let rms = (pcm.iter().map(|sample| sample * sample).sum::<f32>() / FRAME_SAMPLES as f32)
            .sqrt()
            .min(1.0);
        let payload = self
            .encoder
            .encode_auto(pcm, MAX_OPUS_CALL_BYTES)
            .map_err(backend)?;
        self.position = frame_end;
        let timestamp = self.next_timestamp;
        self.next_timestamp = self.next_timestamp.wrapping_add(OPUS_CALL_FRAME_SAMPLES);
        Ok(Some(VoicePacket {
            payload,
            timestamp,
            rms,
            voice_detected,
        }))
    }

    fn set_processing(&mut self, settings: VoiceProcessingSettings) -> Result<(), CallAudioError> {
        self.noise_suppressor.set_settings(settings);
        Ok(())
    }

    fn set_system_audio_mix(&mut self, enabled: bool) -> Result<(), CallAudioError> {
        if !enabled {
            self.system_device = None;
            self.system_converter = None;
            self.system_pcm.clear();
            self.system_position = 0;
            self.system_end = 0;
            return Ok(());
        }
        if self.system_device.is_some() {
            return Ok(());
        }
        let config = MacAudioCaptureConfig::default();
        let device = crate::MacSystemAudioCapture::start(config).map_err(backend)?;
        let converter = AudioFormatConverter::new(device.format(), opus_format(1));
        let capacity = converter
            .output_frames(config.maximum_frames_per_callback())
            .map_err(backend)?
            .saturating_mul(8)
            .saturating_add(FRAME_SAMPLES * 2);
        if capacity > MAX_CAPTURE_CONVERSION {
            return Err(backend("system audio mix exceeds the bounded PCM buffer"));
        }
        self.system_pcm = vec![0.0; capacity];
        self.system_converter = Some(converter);
        self.system_device = Some(device);
        self.system_position = 0;
        self.system_end = 0;
        Ok(())
    }

    fn set_audio_processor(
        &mut self,
        processor: Option<Box<dyn AudioProcessor>>,
    ) -> Result<(), CallAudioError> {
        self.audio_processor = processor;
        Ok(())
    }
}

impl CoreAudioVoiceCapture {
    fn mix_system_frame(&mut self, mic_start: usize, mic_end: usize) -> Result<(), CallAudioError> {
        if self.system_device.is_none() {
            return Ok(());
        }
        while self.system_end - self.system_position < FRAME_SAMPLES {
            let Some(block) = self
                .system_device
                .as_mut()
                .and_then(|device| device.try_next_block())
            else {
                break;
            };
            let converter = self
                .system_converter
                .as_ref()
                .expect("system converter initialized with capture");
            let input_frames =
                block.samples().len() / usize::from(converter.source_format().channels());
            if self.system_position > 0 {
                self.system_pcm
                    .copy_within(self.system_position..self.system_end, 0);
                self.system_end -= self.system_position;
                self.system_position = 0;
            }
            let converted = converter.output_frames(input_frames).map_err(backend)?;
            if converted > self.system_pcm.len().saturating_sub(self.system_end) {
                return Err(backend("system audio mix buffer capacity exceeded"));
            }
            let end = self.system_end + converted;
            converter
                .convert_interleaved(block.samples(), &mut self.system_pcm[self.system_end..end])
                .map_err(backend)?;
            self.system_end = end;
        }
        if self.system_end - self.system_position < FRAME_SAMPLES {
            return Ok(());
        }
        for (mic, system) in self.pcm[mic_start..mic_end]
            .iter_mut()
            .zip(&self.system_pcm[self.system_position..self.system_position + FRAME_SAMPLES])
        {
            *mic = (*mic + *system).clamp(-1.0, 1.0);
        }
        self.system_position += FRAME_SAMPLES;
        Ok(())
    }

    fn fill(&mut self) -> Result<(), CallAudioError> {
        // Limit draining per iteration, even when the endpoint produces tiny blocks.
        for _ in 0..8 {
            let Some(block) = self.device.try_next_block() else {
                return Ok(());
            };
            let metadata = block.metadata();
            if self
                .previous_sequence
                .is_none_or(|previous| metadata.sequence != previous.wrapping_add(1))
            {
                self.position = 0;
                self.end = 0;
                self.rate_remainder = 0;
                self.next_timestamp = (u128::from(metadata.timestamp_ns)
                    * u128::from(OPUS_CLOCK_HZ)
                    / 1_000_000_000) as u32;
                self.encoder.reset();
            }
            self.previous_sequence = Some(metadata.sequence);
            self.pcm.copy_within(self.position..self.end, 0);
            self.end -= self.position;
            self.position = 0;

            let input_rate = u64::from(self.converter.source_format().sample_rate_hz());
            let frames =
                block.samples().len() / usize::from(self.converter.source_format().channels());
            let scaled = frames as u64 * u64::from(OPUS_CLOCK_HZ) + self.rate_remainder;
            let frames_to_keep = (scaled / input_rate) as usize;
            self.rate_remainder = scaled % input_rate;
            if self.converter.source_format() == self.converter.target_format() {
                self.pcm[self.end..self.end + frames].copy_from_slice(block.samples());
            } else {
                self.converter
                    .convert_interleaved(block.samples(), &mut self.pcm[self.end..])
                    .map_err(backend)?;
            }
            self.end += frames_to_keep;
            if self.end >= FRAME_SAMPLES {
                break;
            }
        }
        Ok(())
    }
}

impl VoicePlayback for CoreAudioVoicePlayback {
    fn play_opus(&mut self, input: &[u8]) -> Result<(), CallAudioError> {
        if input.is_empty() || input.len() > 1500 {
            return Err(backend("invalid Opus packet size"));
        }
        let pcm = self.decoder.decode_packet(input).map_err(backend)?;
        if pcm.len() > MAX_DECODE_FRAMES * 2 || !pcm.len().is_multiple_of(2) {
            return Err(backend(
                "decoded Opus packet exceeds the stereo frame budget",
            ));
        }
        if let Some(sink) = &self.render_reference_sink
            && let Ok(block) =
                AudioBlock::new(self.render_sequence, 0, opus_format(2), pcm.to_vec())
        {
            self.render_sequence = self.render_sequence.wrapping_add(1);
            sink.on_render_audio(&block);
        }
        for chunk in pcm.chunks(self.frames_per_submission * 2) {
            let mut buffer = match self.device.try_acquire_buffer() {
                Ok(buffer) => buffer,
                Err(MacAudioPlaybackBufferUnavailable::PoolEmpty) => return Ok(()),
                Err(error) => return Err(backend(error)),
            };
            let frames = self
                .converter
                .convert_interleaved(chunk, buffer.samples_mut())
                .map_err(backend)?;
            match buffer.submit(frames) {
                Ok(_) => {}
                Err(MacAudioPlaybackSubmitError::QueueFull) => return Ok(()),
                Err(error) => return Err(backend(error)),
            }
        }
        Ok(())
    }

    fn set_render_reference_sink(
        &mut self,
        sink: Option<Arc<dyn AudioRenderReferenceSink>>,
    ) -> Result<(), CallAudioError> {
        self.render_reference_sink = sink;
        Ok(())
    }
}

fn endpoint(id: &str) -> Result<u32, CallAudioError> {
    core_audio_endpoint_id(id)
        .ok_or_else(|| backend("invalid or expired CoreAudio endpoint identifier"))
}

fn opus_format(channels: u16) -> AudioFormat {
    AudioFormat::new(OPUS_CLOCK_HZ, channels).expect("fixed Opus format")
}

fn capture_error(error: MacAudioCaptureError) -> CallAudioError {
    match error {
        MacAudioCaptureError::MicrophonePermission(_) => CallAudioError::PermissionDenied,
        error => backend(error),
    }
}

fn backend(error: impl std::fmt::Display) -> CallAudioError {
    CallAudioError::Backend(error.to_string())
}
