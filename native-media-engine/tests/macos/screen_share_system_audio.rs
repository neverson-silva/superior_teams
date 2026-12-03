#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_application::{AudioService, ScreenSharingService};
use superiorteams_media_core::audio::AudioFormatConverter;
use superiorteams_media_platform::{
    MacAudioCaptureConfig, MacAudioPlaybackConfig, MacScreenCaptureConfig, MacTimestampClockDomain,
    NativePlatformAdapters,
};

#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const CHILD_MARKER: &str = "SUPERIORTEAMS_SCREEN_SHARE_SYSTEM_AUDIO_CHILD";

#[test]
#[ignore = "requires macOS 14.2+, Screen Recording and system-audio permissions, a shareable display and an output device; runs headless and does not open a picker"]
fn selected_system_audio_runs_with_screen_capture_and_playback_and_recovers() {
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "selected_system_audio_runs_with_screen_capture_and_playback_and_recovers",
            CHILD_MARKER,
            Duration::from_secs(22),
        );
    }
}

fn run_assertions() {
    let adapters = NativePlatformAdapters;
    let screen_service = ScreenSharingService::new(adapters, ());
    let audio_service = AudioService::new(adapters, adapters, adapters);
    let mut cycle_reports = Vec::new();

    // A complete stop/reopen cycle verifies CoreAudio process-tap and
    // ScreenCaptureKit cleanup, aggregate-device destruction and retry.
    for cycle in 0..2 {
        // Pin the chosen output format/device before creating the aggregate
        // process tap, which may cause CoreAudio to refresh device routes.
        let mut playback = audio_service
            .start_playback("screen-audio-tone", MacAudioPlaybackConfig::default())
            .expect("default CoreAudio playback should start");
        let mut share = screen_service
            .start_capture_with_system_audio(
                &adapters,
                format!("screen-audio-cycle-{cycle}"),
                superiorteams_media_platform::MacScreenCaptureRequest::Display(
                    0,
                    MacScreenCaptureConfig::default(),
                ),
                MacAudioCaptureConfig::new(8, 4096).expect("bounded capture config"),
            )
            .unwrap_or_else(|error| panic!("screen/system-audio start failed: {error}"));

        assert_eq!(
            share.screen().native().timestamp_clock_domain(),
            MacTimestampClockDomain::HostClockNanoseconds
        );
        assert_eq!(
            share.system_audio().native().timestamp_clock_domain(),
            MacTimestampClockDomain::HostClockNanoseconds
        );

        let capture_format = share
            .system_audio_format()
            .expect("system-audio format should be explicit");
        let playback_format = playback.playback_format();
        let converter = AudioFormatConverter::new(capture_format, playback_format);
        let max_converted_samples = converter
            .output_frames(4096)
            .expect("bounded converted frame count")
            .checked_mul(usize::from(playback_format.channels()))
            .expect("bounded converted sample count");
        let mut converted_buffer = vec![0.0_f32; max_converted_samples];

        let deadline = Instant::now() + Duration::from_millis(800);
        let mut phase_frame = 0_u64;
        let mut captured_peak = 0.0_f32;
        let mut converted_blocks = 0_u64;
        let mut audio_timestamps = Vec::new();
        let mut screen_timestamps = Vec::new();
        let mut last_audio_sequence = 0_u64;
        let mut last_audio_timestamp = 0_u64;
        let mut last_screen_timestamp = 0_u64;
        let channels = usize::from(playback_format.channels());
        let playback_period = Duration::from_millis(10);
        let mut next_playback_submit = Instant::now();

        while Instant::now() < deadline {
            let playback_state = playback.metrics();
            let producer_headroom = playback_state
                .queue_capacity
                .saturating_sub(playback_state.queued_blocks)
                >= 2;
            if Instant::now() >= next_playback_submit && producer_headroom {
                submit_tone_block(&mut playback, &mut phase_frame, playback_format, channels);
                next_playback_submit += playback_period;
            }

            while let Some(frame) = share
                .try_next_screen_frame()
                .expect("ScreenCaptureKit stream should remain healthy")
            {
                let timestamp = frame.metadata().timestamp_ns;
                assert!(timestamp > 0);
                assert!(timestamp > last_screen_timestamp);
                last_screen_timestamp = timestamp;
                screen_timestamps.push(timestamp);
            }

            while let Some(block) = share.try_next_system_audio_block() {
                let metadata = block.metadata();
                assert_eq!(metadata.format, capture_format);
                assert!(metadata.sequence > last_audio_sequence);
                assert!(metadata.timestamp_ns > last_audio_timestamp);
                assert!(metadata.frames_per_channel > 0);
                last_audio_sequence = metadata.sequence;
                last_audio_timestamp = metadata.timestamp_ns;
                audio_timestamps.push(metadata.timestamp_ns);
                let samples = if capture_format == playback_format {
                    block.samples()
                } else {
                    let output_frames = converter
                        .convert_interleaved(block.samples(), &mut converted_buffer)
                        .expect("bounded sample-rate/channel conversion should fit");
                    converted_blocks += 1;
                    &converted_buffer[..output_frames * usize::from(playback_format.channels())]
                };
                captured_peak = samples
                    .iter()
                    .fold(captured_peak, |peak, sample| peak.max(sample.abs()));
            }

            std::thread::sleep(Duration::from_millis(1));
        }

        let screen_metrics = share.screen().metrics();
        let capture_metrics = share.system_audio().metrics();
        let playback_metrics = playback.metrics();
        let display = share
            .screen()
            .native()
            .display()
            .expect("capture target should be a display");
        assert!(screen_metrics.frames_complete >= 3);
        assert!(screen_metrics.synchronization_clock_available);
        assert_eq!(screen_metrics.timestamp_fallbacks, 0);
        assert_eq!(screen_metrics.frames_rejected, 0);
        assert_eq!(screen_metrics.queue.dropped_oldest, 0);
        assert!(capture_metrics.blocks_queued > 0);
        assert_eq!(capture_metrics.timestamp_fallbacks, 0);
        assert_eq!(capture_metrics.queue_overflows, 0);
        assert_eq!(capture_metrics.buffer_starvations, 0);
        assert_eq!(capture_metrics.render_failures, 0);
        if capture_format != playback_format {
            assert!(
                converted_blocks > 0,
                "required format conversion was not exercised"
            );
        }
        assert!(playback_metrics.frames_from_queue > 0);
        assert_eq!(playback_metrics.queue_overflows, 0);
        assert_eq!(playback_metrics.buffer_starvations, 0);
        assert!(
            captured_peak > 0.001,
            "process tap did not capture playback tone"
        );
        assert!(timestamps_overlap(&audio_timestamps, &screen_timestamps));

        let (median_nearest_skew_ms, p95_nearest_skew_ms) =
            nearest_timestamp_skew_ms(&audio_timestamps, &screen_timestamps);
        cycle_reports.push(format!(
            "{{\"cycle\":{cycle},\"display_id\":{},\"display_width_pixels\":{},\"display_height_pixels\":{},\"capture_sample_rate_hz\":{},\"capture_channels\":{},\"playback_sample_rate_hz\":{},\"playback_channels\":{},\"format_conversion_blocks\":{converted_blocks},\"screen_frames\":{},\"screen_complete_frames\":{},\"system_audio_blocks\":{},\"tone_peak\":{captured_peak:.6},\"nearest_stream_skew_median_ms\":{median_nearest_skew_ms:.3},\"nearest_stream_skew_p95_ms\":{p95_nearest_skew_ms:.3},\"screen_clock\":\"host_monotonic_nanoseconds\",\"audio_clock\":\"host_monotonic_nanoseconds\",\"screen_timestamp_fallbacks\":{},\"audio_timestamp_fallbacks\":{},\"screen_dropped_oldest\":{},\"screen_rejected\":{},\"audio_queue_overflows\":{},\"audio_buffer_starvations\":{},\"playback_frames_from_queue\":{},\"playback_queue_underflows\":{},\"playback_queue_overflows\":{},\"playback_buffer_starvations\":{},\"stop\":\"clean\"}}",
            display.display_id,
            display.width_pixels,
            display.height_pixels,
            capture_format.sample_rate_hz(),
            capture_format.channels(),
            playback_format.sample_rate_hz(),
            playback_format.channels(),
            screen_metrics.frames_received,
            screen_metrics.frames_complete,
            capture_metrics.blocks_queued,
            screen_metrics.timestamp_fallbacks,
            capture_metrics.timestamp_fallbacks,
            screen_metrics.queue.dropped_oldest,
            screen_metrics.frames_rejected,
            capture_metrics.queue_overflows,
            capture_metrics.buffer_starvations,
            playback_metrics.frames_from_queue,
            playback_metrics.queue_underflows,
            playback_metrics.queue_overflows,
            playback_metrics.buffer_starvations,
        ));

        playback.stop().expect("playback should stop cleanly");
        share
            .stop()
            .expect("screen and system-audio adapters should both stop cleanly");
        share
            .stop()
            .expect("combined stop should be idempotent after successful cleanup");
    }

    println!(
        "{{\"schema\":\"superiorteams.native-media-engine.screen-share-system-audio.v1\",\"result\":\"passed\",\"cycles\":[{}]}}",
        cycle_reports.join(",")
    );
}

fn submit_tone_block(
    playback: &mut superiorteams_media_application::ManagedMediaSession<
        superiorteams_media_platform::MacAudioPlayback,
    >,
    phase_frame: &mut u64,
    format: superiorteams_media_core::audio::AudioFormat,
    channels: usize,
) {
    let mut buffer = match playback.try_acquire_buffer() {
        Ok(buffer) => buffer,
        Err(superiorteams_media_platform::MacAudioPlaybackBufferUnavailable::PoolEmpty) => return,
        Err(superiorteams_media_platform::MacAudioPlaybackBufferUnavailable::Stopped) => {
            panic!("playback stopped before test cleanup")
        }
    };
    let frames = playback
        .maximum_frames_per_buffer()
        .min((format.sample_rate_hz() as usize / 100).max(1));
    for frame_offset in 0..frames {
        let frame = *phase_frame + frame_offset as u64;
        let phase =
            std::f64::consts::TAU * 440.0 * frame as f64 / f64::from(format.sample_rate_hz());
        let sample = phase.sin() as f32 * 0.03;
        let start = frame_offset * channels;
        buffer.samples_mut()[start..start + channels].fill(sample);
    }
    match buffer.submit(frames) {
        Ok(_) => *phase_frame += frames as u64,
        Err(superiorteams_media_platform::MacAudioPlaybackSubmitError::QueueFull) => {}
        Err(error) => panic!("playback buffer submission failed: {error}"),
    }
}

fn timestamps_overlap(audio: &[u64], screen: &[u64]) -> bool {
    let Some((&audio_first, &audio_last)) = audio.first().zip(audio.last()) else {
        return false;
    };
    let Some((&screen_first, &screen_last)) = screen.first().zip(screen.last()) else {
        return false;
    };
    audio_first.max(screen_first) <= audio_last.min(screen_last)
}

fn nearest_timestamp_skew_ms(audio: &[u64], screen: &[u64]) -> (f64, f64) {
    let mut skews = audio
        .iter()
        .map(|audio_timestamp| {
            screen
                .iter()
                .map(|screen_timestamp| audio_timestamp.abs_diff(*screen_timestamp))
                .min()
                .expect("screen timestamps were asserted non-empty") as f64
                / 1_000_000.0
        })
        .collect::<Vec<_>>();
    skews.sort_by(f64::total_cmp);
    let median = skews[skews.len() / 2];
    let p95_index = ((skews.len() - 1) * 95).div_ceil(100);
    (median, skews[p95_index])
}
