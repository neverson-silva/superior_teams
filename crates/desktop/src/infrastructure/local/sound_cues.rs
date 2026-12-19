//! One-shot non-blocking audio cues for message notifications and call lifecycle events.

use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SoundCue {
    MessageReceived,
    CallJoining,
    CallLeft,
    CallDropped,
}

#[derive(Clone, Copy)]
struct ToneNote {
    start_s: f32,
    duration_s: f32,
    freq_hz: f32,
    amplitude: f32,
}

impl SoundCue {
    fn notes(self) -> &'static [ToneNote] {
        match self {
            // Crisp two-note Teams-style notification chime (E5 -> B5).
            Self::MessageReceived => &[
                ToneNote {
                    start_s: 0.0,
                    duration_s: 0.11,
                    freq_hz: 659.25,
                    amplitude: 0.16,
                },
                ToneNote {
                    start_s: 0.065,
                    duration_s: 0.17,
                    freq_hz: 987.77,
                    amplitude: 0.18,
                },
            ],
            // Warm ascending arpeggio when entering/connecting to a call (C5 -> E5 -> G5).
            Self::CallJoining => &[
                ToneNote {
                    start_s: 0.0,
                    duration_s: 0.12,
                    freq_hz: 523.25,
                    amplitude: 0.15,
                },
                ToneNote {
                    start_s: 0.075,
                    duration_s: 0.13,
                    freq_hz: 659.25,
                    amplitude: 0.16,
                },
                ToneNote {
                    start_s: 0.15,
                    duration_s: 0.22,
                    freq_hz: 783.99,
                    amplitude: 0.18,
                },
            ],
            // Clean descending hangup chime when leaving a call (G5 -> C5).
            Self::CallLeft => &[
                ToneNote {
                    start_s: 0.0,
                    duration_s: 0.11,
                    freq_hz: 783.99,
                    amplitude: 0.16,
                },
                ToneNote {
                    start_s: 0.08,
                    duration_s: 0.22,
                    freq_hz: 523.25,
                    amplitude: 0.17,
                },
            ],
            // Distinct three-note descending cue when a call drops/fails (E5 -> C5 -> G4).
            Self::CallDropped => &[
                ToneNote {
                    start_s: 0.0,
                    duration_s: 0.11,
                    freq_hz: 659.25,
                    amplitude: 0.16,
                },
                ToneNote {
                    start_s: 0.10,
                    duration_s: 0.12,
                    freq_hz: 523.25,
                    amplitude: 0.16,
                },
                ToneNote {
                    start_s: 0.21,
                    duration_s: 0.24,
                    freq_hz: 392.00,
                    amplitude: 0.18,
                },
            ],
        }
    }

    fn total_duration_s(self) -> f32 {
        self.notes()
            .iter()
            .map(|note| note.start_s + note.duration_s)
            .fold(0.0_f32, f32::max)
    }

    pub(crate) fn render_sample(self, frame: u64, sample_rate_hz: f32) -> f32 {
        if sample_rate_hz <= 0.0 {
            return 0.0;
        }
        let t = frame as f32 / sample_rate_hz;
        let mut sum = 0.0_f32;
        for note in self.notes() {
            let local = t - note.start_s;
            if local < 0.0 || local > note.duration_s {
                continue;
            }
            let attack = (local / 0.008).min(1.0);
            let decay = (-local * 14.0 / note.duration_s.max(0.08)).exp();
            let tail = ((note.duration_s - local) / 0.020).clamp(0.0, 1.0);
            let env = attack * decay * tail;
            let fundamental = (local * note.freq_hz * std::f32::consts::TAU).sin();
            let harmonic = (local * note.freq_hz * 2.0 * std::f32::consts::TAU).sin() * 0.22;
            sum += (fundamental + harmonic) * note.amplitude * env;
        }
        sum.clamp(-0.85, 0.85)
    }
}

pub(crate) fn play(cue: SoundCue, speaker: Option<String>) {
    crate::app_backend::runtime_handle().spawn_blocking(move || {
        if let Err(error) = play_blocking(cue, speaker) {
            eprintln!("[sound-cues] playback unavailable for {cue:?}: {error}");
        }
    });
}

#[cfg(target_os = "macos")]
fn play_blocking(cue: SoundCue, speaker: Option<String>) -> Result<(), String> {
    use superiorteams_media_engine::{MacAudioPlaybackConfig, NativeMediaEngine};

    let engine = NativeMediaEngine::for_host();
    let base_config = || MacAudioPlaybackConfig::new(8, 1024).map_err(|e| e.to_string());
    let mut config = base_config()?;
    let custom_device = speaker.as_deref().and_then(|id| {
        id.strip_prefix("coreaudio:")
            .unwrap_or(id)
            .parse::<u32>()
            .ok()
    });
    if let Some(id) = custom_device {
        config = config.with_device_id(id);
    }
    let mut session = match engine.audio().start_playback("sound-cue", config) {
        Ok(session) => session,
        Err(_) if custom_device.is_some() => engine
            .audio()
            .start_playback("sound-cue", base_config()?)
            .map_err(|e| e.to_string())?,
        Err(error) => return Err(error.to_string()),
    };
    let format = session.playback_format();
    let rate = format.sample_rate_hz() as f32;
    let channels = usize::from(format.channels());
    let chunk_frames = (rate / 100.0).max(1.0) as usize;
    let total_frames = ((cue.total_duration_s() + 0.08) * rate).ceil() as u64;
    let mut frame = 0_u64;
    let deadline =
        std::time::Instant::now() + Duration::from_secs_f32(cue.total_duration_s() + 1.5);

    while frame < total_frames && std::time::Instant::now() < deadline {
        if let Ok(mut buffer) = session.try_acquire_buffer() {
            let frames = chunk_frames
                .min(buffer.maximum_frames_per_channel())
                .min((total_frames - frame) as usize);
            let mut next_frame = frame;
            for output in buffer.samples_mut()[..frames * channels].chunks_exact_mut(channels) {
                output.fill(cue.render_sample(next_frame, rate));
                next_frame += 1;
            }
            match buffer.submit(frames) {
                Ok(_) => frame = next_frame,
                Err(error) if error.to_string().contains("queue is full") => {
                    std::thread::sleep(Duration::from_millis(8));
                }
                Err(error) => return Err(error.to_string()),
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    std::thread::sleep(Duration::from_millis(120));
    session.stop().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn play_blocking(cue: SoundCue, speaker: Option<String>) -> Result<(), String> {
    use superiorteams_media_engine::{InterleavedAudioPlaybackSessionPort, NativeMediaEngine};

    let engine = NativeMediaEngine::for_host();
    let mut session = engine
        .audio()
        .start_playback("sound-cue", speaker)
        .map_err(|e| e.to_string())?;
    let rate = 48_000.0_f32;
    let total_frames = ((cue.total_duration_s() + 0.08) * rate).ceil() as u64;
    let mut samples = vec![0.0_f32; 960];
    let mut frame = 0_u64;
    while frame < total_frames {
        for stereo in samples.chunks_exact_mut(2) {
            let value = if frame < total_frames {
                let s = cue.render_sample(frame, rate);
                frame += 1;
                s
            } else {
                0.0
            };
            stereo.fill(value);
        }
        session
            .native()
            .try_submit_interleaved(&samples)
            .map_err(|e| e.to_string())?;
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(40));
    session.stop().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn play_blocking(cue: SoundCue, _: Option<String>) -> Result<(), String> {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut core::ffi::c_void, flags: u32) -> i32;
    }
    let alias_name = match cue {
        SoundCue::MessageReceived => "Notification.Default\0",
        SoundCue::CallJoining => "SystemNotification\0",
        SoundCue::CallLeft | SoundCue::CallDropped => "SystemExit\0",
    };
    let alias = alias_name.encode_utf16().collect::<Vec<_>>();
    // SND_ALIAS | SND_ASYNC | SND_NODEFAULT
    let result = unsafe { PlaySoundW(alias.as_ptr(), std::ptr::null_mut(), 0x10000 | 1 | 2) };
    if result == 0 {
        return Err("Windows sound cue is unavailable".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::SoundCue;

    #[test]
    fn sound_cues_produce_bounded_samples_and_silence_after_end() {
        for cue in [
            SoundCue::MessageReceived,
            SoundCue::CallJoining,
            SoundCue::CallLeft,
            SoundCue::CallDropped,
        ] {
            let rate = 48_000.0;
            let active_frames = (cue.total_duration_s() * rate) as u64;
            let mut max_abs = 0.0_f32;
            for frame in 0..active_frames {
                let sample = cue.render_sample(frame, rate);
                assert!(sample.is_finite());
                assert!(sample.abs() <= 0.85);
                max_abs = max_abs.max(sample.abs());
            }
            assert!(max_abs > 0.02, "expected audible energy for {cue:?}");
            assert_eq!(cue.render_sample(active_frames + 5_000, rate), 0.0);
        }
    }
}
