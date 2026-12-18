use std::{f32::consts::TAU, sync::mpsc::Receiver};

use superiorteams_media_application::ports::audio::{
    AudioCheckError, AudioCheckPort, AudioCheckSession, AudioPlaybackPort, MicrophoneCapturePort,
};

use super::{NativePlatformAdapters, core_audio_endpoint_id};
use crate::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioPlayback, MacAudioPlaybackConfig,
    MacAudioPlaybackSubmitError, request_microphone_access,
};

struct CoreAudioCheck {
    microphone: MacAudioCapture,
    speaker: MacAudioPlayback,
    microphone_queue_capacity: usize,
    tone_frames: usize,
    submitted: usize,
    saw_microphone: bool,
}

impl AudioCheckPort for NativePlatformAdapters {
    fn request_audio_check_permission(&self) -> Result<Receiver<bool>, AudioCheckError> {
        request_microphone_access().map_err(failure)
    }

    fn open_audio_check(
        &self,
        microphone: Option<&str>,
        speaker: Option<&str>,
    ) -> Result<Box<dyn AudioCheckSession>, AudioCheckError> {
        let mut mic_config = MacAudioCaptureConfig::default();
        if let Some(id) = microphone {
            mic_config = mic_config.with_device_id(core_audio_id(id)?);
        }
        let mut speaker_config = MacAudioPlaybackConfig::default();
        if let Some(id) = speaker {
            speaker_config = speaker_config.with_device_id(core_audio_id(id)?);
        }

        let microphone = self.start_microphone(mic_config).map_err(failure)?;
        let speaker = self.start_playback(speaker_config).map_err(failure)?;
        let tone_frames = speaker.format().sample_rate_hz() as usize * 36 / 100;

        Ok(Box::new(CoreAudioCheck {
            microphone,
            speaker,
            microphone_queue_capacity: mic_config.queue_capacity(),
            tone_frames,
            submitted: 0,
            saw_microphone: false,
        }))
    }
}

impl AudioCheckSession for CoreAudioCheck {
    fn poll_level(&mut self) -> Result<Option<f32>, AudioCheckError> {
        if self.microphone.metrics().permission_revoked {
            return Err(AudioCheckError::PermissionDenied);
        }
        let format = self.speaker.format();
        let channels = usize::from(format.channels());
        while self.submitted < self.tone_frames {
            let Ok(mut buffer) = self.speaker.try_acquire_buffer() else {
                break;
            };
            let frames =
                (self.tone_frames - self.submitted).min(buffer.maximum_frames_per_channel());
            for (offset, frame) in buffer.samples_mut()[..frames * channels]
                .chunks_exact_mut(channels)
                .enumerate()
            {
                let position = (self.submitted + offset) as f32;
                let phase = TAU * 440.0 * position / format.sample_rate_hz() as f32;
                let envelope = 1.0 - position / self.tone_frames as f32;
                frame.fill(phase.sin() * 0.06 * envelope);
            }
            match buffer.submit(frames) {
                Ok(_) => self.submitted += frames,
                Err(MacAudioPlaybackSubmitError::QueueFull) => break,
                Err(error) => return Err(failure(error)),
            }
        }

        let mut energy = 0.0;
        let mut samples = 0;
        for _ in 0..self.microphone_queue_capacity {
            let Some(block) = self.microphone.try_next_block() else {
                break;
            };
            for &sample in block.samples() {
                energy += sample * sample;
                samples += 1;
            }
        }
        if samples == 0 {
            return Ok(None);
        }
        self.saw_microphone = true;
        Ok(Some((energy / samples as f32).sqrt().min(1.0)))
    }

    fn finish(&mut self, completed: bool) -> Result<(), AudioCheckError> {
        let played = self.speaker.metrics().frames_from_queue;
        let mic_stop = self.microphone.stop();
        let speaker_stop = self.speaker.stop();
        mic_stop.map_err(failure)?;
        speaker_stop.map_err(failure)?;
        if completed && (!self.saw_microphone || played < self.tone_frames as u64) {
            return Err(failure(
                "the microphone delivered no audio blocks or playback did not finish",
            ));
        }
        Ok(())
    }
}

fn core_audio_id(id: &str) -> Result<u32, AudioCheckError> {
    core_audio_endpoint_id(id)
        .ok_or_else(|| failure("invalid or expired CoreAudio endpoint identifier"))
}

fn failure(error: impl std::fmt::Display) -> AudioCheckError {
    AudioCheckError::Backend(error.to_string())
}
