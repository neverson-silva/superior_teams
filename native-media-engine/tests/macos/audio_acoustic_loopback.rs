#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError, MacAudioDirection,
    MacAudioPlayback, MacAudioPlaybackBufferUnavailable, MacAudioPlaybackConfig,
    MacAudioPlaybackError, MacAudioPlaybackSubmitError, discover_audio_devices,
};
#[path = "support.rs"]
mod support;

const TONE_HZ: f64 = 440.0;
const TONE_AMPLITUDE: f32 = 0.08;
const TONE_DURATION: Duration = Duration::from_millis(500);
const MIN_LOOPBACK_AMPLITUDE: f64 = 0.002;

#[test]
fn tone_analyzer_measures_a_known_interleaved_signal() {
    let sample_rate = 48_000_u32;
    let frames = sample_rate as usize;
    let channels = 2_usize;
    let samples = (0..frames)
        .flat_map(|frame| {
            let phase = std::f64::consts::TAU * TONE_HZ * frame as f64 / f64::from(sample_rate);
            let sample = (phase.sin() * 0.1) as f32;
            [sample, sample]
        })
        .collect::<Vec<_>>();

    let measured = tone_amplitude(&samples, channels, sample_rate, TONE_HZ);
    assert!((measured - 0.1).abs() < 0.001);
    assert_eq!(
        tone_amplitude(&[0.0_f32; 128], channels, sample_rate, TONE_HZ),
        0.0
    );
}

#[test]
#[ignore = "requires an authorized microphone and acoustic default output; emits a 440 Hz diagnostic tone for 500 ms"]
fn default_output_tone_is_detected_by_the_microphone() {
    const CHILD_MARKER: &str = "SUPERIORTEAMS_ACOUSTIC_LOOPBACK_TEST_CHILD";
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_acoustic_loopback_assertions();
    } else {
        support::run_ignored_hardware_test(
            "default_output_tone_is_detected_by_the_microphone",
            CHILD_MARKER,
        );
    }
}

fn run_acoustic_loopback_assertions() {
    let input_device_id = configured_device_id("SUPERIORTEAMS_ACOUSTIC_INPUT_DEVICE_ID");
    let output_device_id = configured_device_id("SUPERIORTEAMS_ACOUSTIC_OUTPUT_DEVICE_ID");
    let (input_device, output_device) = support::retry_resource_with_policy(
        "CoreAudio default microphone and output inventory",
        support::DEVICE_RETRY_TIMEOUT,
        support::DEVICE_RETRY_INTERVAL,
        || {
            let devices = discover_audio_devices()?;
            let input = devices
                .iter()
                .find(|device| {
                    device.direction == MacAudioDirection::Input
                        && input_device_id.map_or(device.is_default, |id| device.device_id == id)
                })
                .cloned()
                .ok_or_else(|| match input_device_id {
                    Some(id) => format!("microphone input device {id} is absent"),
                    None => "no default microphone input device".to_owned(),
                })?;
            let output = devices
                .iter()
                .find(|device| {
                    device.direction == MacAudioDirection::Output
                        && output_device_id.map_or(device.is_default, |id| device.device_id == id)
                })
                .cloned()
                .ok_or_else(|| match output_device_id {
                    Some(id) => format!("audio output device {id} is absent"),
                    None => "no default audio output device".to_owned(),
                })?;
            Ok::<_, String>((input, output))
        },
        |_| true,
    )
    .expect(
        "CoreAudio default input and output devices should become available within five seconds",
    );

    let (mut capture, baseline_block) = support::retry_device_until_signal(
        "CoreAudio default microphone input",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || {
            MacAudioCapture::start_with_device_id(
                input_device.device_id,
                MacAudioCaptureConfig::default(),
            )
        },
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(block) = capture.try_next_block() {
                    return Some(block);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacAudioCapture::stop,
        |error| {
            matches!(
                error,
                MacAudioCaptureError::NoDefaultInputDevice | MacAudioCaptureError::AudioUnit(_)
            )
        },
    )
    .expect("grant microphone access and connect an input device; startup and first-block acquisition retry for five seconds");

    let capture_format = capture.format();
    let baseline = tone_amplitude(
        baseline_block.samples(),
        usize::from(capture_format.channels()),
        capture_format.sample_rate_hz(),
        TONE_HZ,
    );

    let (mut playback, _) = support::retry_device_until_signal(
        "CoreAudio default output",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || {
            MacAudioPlayback::start_with_device_id(
                output_device.device_id,
                MacAudioPlaybackConfig::default(),
            )
        },
        |playback, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                let callbacks = playback.metrics().callbacks;
                if callbacks > 0 {
                    return Some(callbacks);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        MacAudioPlayback::stop,
        |error| {
            matches!(
                error,
                MacAudioPlaybackError::NoDefaultOutputDevice
                    | MacAudioPlaybackError::AudioUnit(_)
                    | MacAudioPlaybackError::AudioQueue { .. }
            )
        },
    )
    .expect("connect an output device; startup and first render callback retry for five seconds");

    let output_format = playback.format();
    assert!(output_format.channels() > 0);
    let target_frames =
        (f64::from(output_format.sample_rate_hz()) * TONE_DURATION.as_secs_f64()).round() as u64;
    let channel_count = usize::from(output_format.channels());
    let frames_per_buffer = playback.maximum_frames_per_buffer().min(1024);
    let mut submitted_frames = 0_u64;
    let mut captured_samples = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(4);

    while submitted_frames < target_frames || playback.metrics().frames_from_queue < target_frames {
        assert!(
            Instant::now() < deadline,
            "acoustic speaker loopback remained unavailable for four seconds; check output volume, microphone placement, and that the default output is a physical speaker"
        );

        while let Some(block) = capture.try_next_block() {
            captured_samples.extend_from_slice(block.samples());
        }

        if submitted_frames < target_frames {
            let mut buffer = match playback.try_acquire_buffer() {
                Ok(buffer) => buffer,
                Err(MacAudioPlaybackBufferUnavailable::PoolEmpty) => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(MacAudioPlaybackBufferUnavailable::Stopped) => {
                    panic!("CoreAudio output stopped while queuing the acoustic diagnostic tone")
                }
            };

            let frames = (target_frames - submitted_frames).min(frames_per_buffer as u64) as usize;
            for frame_offset in 0..frames {
                let frame = submitted_frames + frame_offset as u64;
                let phase = std::f64::consts::TAU * TONE_HZ * frame as f64
                    / f64::from(output_format.sample_rate_hz());
                let sample = (phase.sin() as f32) * TONE_AMPLITUDE;
                let sample_start = frame_offset * channel_count;
                buffer.samples_mut()[sample_start..sample_start + channel_count].fill(sample);
            }

            match buffer.submit(frames) {
                Ok(_) => submitted_frames += frames as u64,
                Err(MacAudioPlaybackSubmitError::QueueFull) => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("could not submit the acoustic diagnostic tone: {error}"),
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    let drain_deadline = Instant::now() + Duration::from_millis(150);
    while Instant::now() < drain_deadline {
        while let Some(block) = capture.try_next_block() {
            captured_samples.extend_from_slice(block.samples());
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let playback_metrics = playback.metrics();
    let capture_metrics = capture.metrics();
    playback
        .stop()
        .expect("CoreAudio output should stop after the acoustic test");
    capture
        .stop()
        .expect("CoreAudio microphone should stop after the acoustic test");

    let captured_amplitude = tone_amplitude(
        &captured_samples,
        usize::from(capture_format.channels()),
        capture_format.sample_rate_hz(),
        TONE_HZ,
    );
    eprintln!(
        "acoustic loopback: output `{}` (id {}), microphone `{}` (id {}), output={} Hz/{} ch, microphone={} Hz/{} ch, played={} frames, captured={} frames, baseline@440Hz={baseline:.5}, microphone@440Hz={captured_amplitude:.5}",
        output_device.name,
        output_device.device_id,
        input_device.name,
        input_device.device_id,
        output_format.sample_rate_hz(),
        output_format.channels(),
        capture_format.sample_rate_hz(),
        capture_format.channels(),
        playback_metrics.frames_from_queue,
        captured_samples.len() / usize::from(capture_format.channels()),
    );
    assert!(
        captured_amplitude >= MIN_LOOPBACK_AMPLITUDE
            && captured_amplitude > baseline * 1.5 + MIN_LOOPBACK_AMPLITUDE,
        "acoustic speaker loopback remained unavailable for this attempt: 440 Hz amplitude {captured_amplitude:.5}, ambient baseline {baseline:.5}; check output volume, microphone placement, and physical speaker routing"
    );
    assert!(playback_metrics.frames_from_queue >= target_frames);
    assert!(capture_metrics.callbacks > 0);
    assert_eq!(capture_metrics.render_failures, 0);
    assert_eq!(capture_metrics.oversized_callbacks, 0);
}

fn configured_device_id(variable_name: &str) -> Option<u32> {
    std::env::var(variable_name).ok().map(|value| {
        value.parse::<u32>().unwrap_or_else(|error| {
            panic!("{variable_name} must be a CoreAudio device ID: {error}")
        })
    })
}

fn tone_amplitude(samples: &[f32], channels: usize, sample_rate_hz: u32, frequency_hz: f64) -> f64 {
    if channels == 0 || sample_rate_hz == 0 || samples.len() < channels * 64 {
        return 0.0;
    }

    let frame_count = samples.len() / channels;
    let sample_rate = f64::from(sample_rate_hz);
    let mut maximum_amplitude: f64 = 0.0;

    for channel in 0..channels {
        let mut in_phase = 0.0;
        let mut quadrature = 0.0;
        for frame in 0..frame_count {
            let phase = std::f64::consts::TAU * frequency_hz * frame as f64 / sample_rate;
            let sample = f64::from(samples[frame * channels + channel]);
            in_phase += sample * phase.cos();
            quadrature += sample * phase.sin();
        }
        maximum_amplitude =
            maximum_amplitude.max(2.0 * in_phase.hypot(quadrature) / frame_count as f64);
    }

    maximum_amplitude
}
