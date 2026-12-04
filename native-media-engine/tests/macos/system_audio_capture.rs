#![cfg(target_os = "macos")]

use std::{
    fmt,
    time::{Duration, Instant},
};

use superiorteams_media_platform::{
    MacAudioCaptureConfig, MacAudioCaptureError, MacAudioPlayback, MacAudioPlaybackConfig,
    MacAudioPlaybackError, MacAudioPlaybackSubmitError, MacSystemAudioCapture,
    MacSystemAudioCaptureError,
};
#[path = "support.rs"]
mod support;

#[test]
#[ignore = "requires macOS 14.2+ and user-granted system-audio recording permission; retries native startup in bounded subprocesses and may show the macOS privacy prompt"]
fn authorized_core_audio_tap_captures_output_tone_and_stops() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_SYSTEM_AUDIO_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_capture_assertions();
    } else {
        support::run_ignored_hardware_test(
            "authorized_core_audio_tap_captures_output_tone_and_stops",
            CHILD_MARKER,
        );
    }
}

fn run_capture_assertions() {
    let (mut rig, signal) = support::retry_device_until_signal(
        "CoreAudio system-output tap and default output",
        support::SignalRetryPolicy::for_device(Duration::from_secs(2)),
        start_rig,
        play_tone_until_captured,
        stop_rig,
        is_retryable,
    )
    .expect("grant system-audio permission and connect an output; startup and signal retry for five seconds");

    let playback_metrics = rig.playback.metrics();
    let capture_metrics = rig.capture.metrics();
    stop_rig(&mut rig).expect("system-audio capture rig should stop cleanly");
    stop_rig(&mut rig).expect("system-audio capture rig stop should be idempotent");

    assert!(signal.peak > 0.001, "tap did not capture the output tone");
    assert!(playback_metrics.frames_from_queue >= signal.target_frames);
    assert_eq!(capture_metrics.render_failures, 0);
}

struct SystemAudioRig {
    capture: MacSystemAudioCapture,
    playback: MacAudioPlayback,
}

struct SystemAudioSignal {
    peak: f32,
    target_frames: u64,
}

#[derive(Debug)]
enum SystemAudioRigError {
    Capture(MacSystemAudioCaptureError),
    Playback(MacAudioPlaybackError),
}

impl fmt::Display for SystemAudioRigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capture(error) => write!(formatter, "system-audio capture: {error}"),
            Self::Playback(error) => write!(formatter, "default audio output: {error}"),
        }
    }
}

fn start_rig() -> Result<SystemAudioRig, SystemAudioRigError> {
    let capture = MacSystemAudioCapture::start(MacAudioCaptureConfig::default())
        .map_err(SystemAudioRigError::Capture)?;
    let playback = MacAudioPlayback::start_default(MacAudioPlaybackConfig::default())
        .map_err(SystemAudioRigError::Playback)?;
    Ok(SystemAudioRig { capture, playback })
}

fn play_tone_until_captured(
    rig: &mut SystemAudioRig,
    timeout: Duration,
) -> Option<SystemAudioSignal> {
    let deadline = Instant::now() + timeout;
    let format = rig.playback.format();
    let channels = usize::from(format.channels());
    let target_frames = (format.sample_rate_hz() / 4).max(1) as u64;
    let mut submitted_frames = 0_u64;

    while submitted_frames < target_frames {
        if Instant::now() >= deadline {
            return None;
        }
        let mut buffer = match rig.playback.try_acquire_buffer() {
            Ok(buffer) => buffer,
            Err(superiorteams_media_platform::MacAudioPlaybackBufferUnavailable::PoolEmpty) => {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(superiorteams_media_platform::MacAudioPlaybackBufferUnavailable::Stopped) => {
                return None;
            }
        };
        let frame_limit = rig.playback.maximum_frames_per_buffer().min(1024);
        let frames = (target_frames - submitted_frames).min(frame_limit as u64) as usize;
        for frame_offset in 0..frames {
            let frame = submitted_frames + frame_offset as u64;
            let phase =
                std::f64::consts::TAU * 440.0 * frame as f64 / f64::from(format.sample_rate_hz());
            let sample = (phase.sin() as f32) * 0.03;
            let start = frame_offset * channels;
            buffer.samples_mut()[start..start + channels].fill(sample);
        }
        match buffer.submit(frames) {
            Ok(_) => submitted_frames += frames as u64,
            Err(MacAudioPlaybackSubmitError::QueueFull) => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => return None,
        }
    }

    let mut peak = 0.0_f32;
    while Instant::now() < deadline {
        update_capture_peak(&mut rig.capture, &mut peak);
        let playback_frames = rig.playback.metrics().frames_from_queue;
        if peak > 0.001 && playback_frames >= target_frames {
            return Some(SystemAudioSignal {
                peak,
                target_frames,
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

fn update_capture_peak(capture: &mut MacSystemAudioCapture, peak: &mut f32) {
    while let Some(block) = capture.try_next_block() {
        *peak = block
            .samples()
            .iter()
            .fold(*peak, |current, sample| current.max(sample.abs()));
        assert!(block.metadata().sequence > 0);
        assert!(block.metadata().timestamp_ns > 0);
        assert!(block.metadata().frames_per_channel > 0);
    }
}

fn stop_rig(rig: &mut SystemAudioRig) -> Result<(), SystemAudioRigError> {
    let playback_result = rig.playback.stop().map_err(SystemAudioRigError::Playback);
    let capture_result = rig.capture.stop().map_err(SystemAudioRigError::Capture);
    playback_result.and(capture_result)
}

fn is_retryable(error: &SystemAudioRigError) -> bool {
    match error {
        SystemAudioRigError::Capture(MacSystemAudioCaptureError::CoreAudio {
            operation, ..
        }) => {
            matches!(
                *operation,
                "find default output device for system-audio aggregate"
                    | "read default output device UID"
                    | "create system-audio process tap"
                    | "create system-audio aggregate device"
                    | "wait for system-audio aggregate to become alive"
            )
        }
        SystemAudioRigError::Capture(MacSystemAudioCaptureError::AudioCapture(error)) => {
            match error {
                MacAudioCaptureError::NoDefaultInputDevice | MacAudioCaptureError::AudioUnit(_) => {
                    true
                }
                MacAudioCaptureError::CoreAudio { operation, .. } => matches!(
                    *operation,
                    "create system-audio IOProc"
                        | "start system-audio IOProc"
                        | "query system-audio aggregate output streams"
                        | "disable system-audio IOProc output streams"
                ),
                _ => false,
            }
        }
        SystemAudioRigError::Playback(error) => matches!(
            error,
            MacAudioPlaybackError::NoDefaultOutputDevice
                | MacAudioPlaybackError::AudioUnit(_)
                | MacAudioPlaybackError::AudioQueue { .. }
        ),
        SystemAudioRigError::Capture(MacSystemAudioCaptureError::UnsupportedMacOsVersion) => false,
    }
}
