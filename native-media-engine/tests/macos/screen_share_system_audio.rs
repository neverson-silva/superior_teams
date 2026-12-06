#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use superiorteams_media_application::{AudioService, ScreenSharingService};
use superiorteams_media_core::{audio::AudioFormatConverter, frame::NativeResourceKind};
use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError, MacAudioPlaybackConfig,
    MacCameraCapture, MacCameraCaptureError, MacCameraDeviceInfo, MacScreenCaptureConfig,
    MacTimestampClockDomain, NativePlatformAdapters, discover_cameras,
};

#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const CHILD_MARKER: &str = "SUPERIORTEAMS_SCREEN_SHARE_SYSTEM_AUDIO_CHILD";
const CYCLE_DURATION: Duration = Duration::from_secs(60);
const AUDIBLE_TONE_DURATION: Duration = Duration::from_secs(2);

#[test]
#[ignore = "requires an authorized external camera, microphone, Screen Recording and system-audio permissions, a shareable display and output device; runs concurrent headless AV streams and emits a low-level 440 Hz tone for 2 seconds per cycle"]
fn concurrent_camera_microphone_screen_and_system_audio_recover() {
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_assertions();
    } else {
        support::run_ignored_hardware_test_with_timeout(
            "concurrent_camera_microphone_screen_and_system_audio_recover",
            CHILD_MARKER,
            Duration::from_secs(240),
        );
    }
}

fn run_assertions() {
    let adapters = NativePlatformAdapters;
    let screen_service = ScreenSharingService::new(adapters, ());
    let audio_service = AudioService::new(adapters, adapters, adapters);
    let camera = support::retry_device(
        "AVFoundation external camera inventory",
        || {
            let mut cameras = discover_cameras()
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|camera| {
                    camera.connected
                        && !camera.suspended
                        && camera.external
                        && !camera.name.to_ascii_lowercase().contains("iriun")
                })
                .collect::<Vec<_>>();
            cameras.sort_by_key(|camera| !camera.name.to_ascii_lowercase().contains("c920"));
            cameras
                .into_iter()
                .next()
                .ok_or_else(|| "no connected physical external camera is available".to_owned())
        },
        |_| true,
    )
    .expect("connect or enable an authorized external camera; inventory retries for five seconds");
    println!(
        "MACOS_CONCURRENT_MEDIA_CAMERA name={:?} unique_id={:?}",
        camera.name, camera.unique_id
    );
    let mut cycle_reports = Vec::new();

    // A complete stop/reopen cycle verifies simultaneous device ownership,
    // CoreAudio process-tap/aggregate cleanup and ScreenCaptureKit recovery.
    for cycle in 0..2 {
        let process_usage_start = read_process_usage();
        let cycle_started = Instant::now();
        // Pin the chosen output format/device before creating the aggregate
        // process tap, which may cause CoreAudio to refresh device routes.
        let mut playback = audio_service
            .start_playback("screen-audio-tone", MacAudioPlaybackConfig::default())
            .expect("default CoreAudio playback should start");
        let (mut camera_capture, first_camera_frame) = start_camera_capture(&camera);
        let (mut microphone, first_microphone_block) = start_microphone_capture();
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

        let first_camera_metadata = first_camera_frame.metadata();
        assert!(first_camera_metadata.timestamp_ns > 0);
        assert_eq!(
            first_camera_frame.native_resource_kind(),
            Some(NativeResourceKind::GpuSurface)
        );
        assert!(first_camera_frame.cpu_bytes().is_none());
        let mut camera_timestamps = vec![first_camera_metadata.timestamp_ns];
        let mut last_camera_sequence = first_camera_metadata.sequence;
        let mut camera_frames_consumed = 1_u64;
        drop(first_camera_frame);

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

        let deadline = Instant::now() + CYCLE_DURATION;
        let tone_deadline = Instant::now() + AUDIBLE_TONE_DURATION;
        let mut phase_frame = 0_u64;
        let mut captured_peak = 0.0_f32;
        let mut converted_blocks = 0_u64;
        let mut audio_timestamps = Vec::new();
        let mut screen_timestamps = Vec::new();
        let microphone_format = microphone.format();
        let mut microphone_timestamps = Vec::new();
        let mut last_microphone_sequence = 0_u64;
        let mut last_microphone_timestamp = 0_u64;
        let mut microphone_peak = 0.0_f64;
        let mut microphone_sum_squared = 0.0_f64;
        let mut microphone_sample_count = 0_u64;
        record_microphone_block(
            first_microphone_block,
            microphone_format,
            &mut last_microphone_sequence,
            &mut last_microphone_timestamp,
            &mut microphone_timestamps,
            &mut microphone_peak,
            &mut microphone_sum_squared,
            &mut microphone_sample_count,
        );
        let mut last_audio_sequence = 0_u64;
        let mut last_audio_timestamp = 0_u64;
        let mut last_screen_timestamp = 0_u64;
        let channels = usize::from(playback_format.channels());
        let playback_period = Duration::from_millis(10);
        let mut next_playback_submit = Instant::now();
        let mut playback_underflows_after_five_seconds = None;

        let measurement_started = Instant::now();
        while Instant::now() < deadline {
            let playback_state = playback.metrics();
            if playback_underflows_after_five_seconds.is_none()
                && measurement_started.elapsed() >= Duration::from_secs(5)
            {
                playback_underflows_after_five_seconds = Some(playback_state.queue_underflows);
            }
            let producer_headroom = playback_state
                .queue_capacity
                .saturating_sub(playback_state.queued_blocks)
                >= 2;
            if Instant::now() >= next_playback_submit && producer_headroom {
                submit_tone_or_silence_block(
                    &mut playback,
                    &mut phase_frame,
                    playback_format,
                    channels,
                    Instant::now() < tone_deadline,
                );
                next_playback_submit += playback_period;
            }

            while let Some(frame) = share
                .try_next_screen_frame()
                .expect("ScreenCaptureKit stream should remain healthy")
            {
                let timestamp = frame.metadata().timestamp_ns;
                assert!(timestamp > 0);
                assert!(timestamp > last_screen_timestamp);
                assert_eq!(
                    frame.native_resource_kind(),
                    Some(NativeResourceKind::GpuSurface)
                );
                assert!(frame.cpu_bytes().is_none());
                last_screen_timestamp = timestamp;
                screen_timestamps.push(timestamp);
            }

            while let Some(frame) = camera_capture.try_next_frame() {
                let metadata = frame.metadata();
                assert!(metadata.timestamp_ns > last_camera_timestamp(&camera_timestamps));
                assert!(metadata.sequence > last_camera_sequence);
                assert_eq!(
                    frame.native_resource_kind(),
                    Some(NativeResourceKind::GpuSurface)
                );
                assert!(frame.cpu_bytes().is_none());
                last_camera_sequence = metadata.sequence;
                camera_frames_consumed += 1;
                camera_timestamps.push(metadata.timestamp_ns);
            }

            while let Some(block) = microphone.try_next_block() {
                record_microphone_block(
                    block,
                    microphone_format,
                    &mut last_microphone_sequence,
                    &mut last_microphone_timestamp,
                    &mut microphone_timestamps,
                    &mut microphone_peak,
                    &mut microphone_sum_squared,
                    &mut microphone_sample_count,
                );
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

        let measurement_elapsed_seconds = measurement_started.elapsed().as_secs_f64();
        let screen_metrics = share.screen().metrics();
        let capture_metrics = share.system_audio().metrics();
        let playback_metrics = playback.metrics();
        let camera_metrics = camera_capture.metrics();
        let microphone_metrics = microphone.metrics();
        let playback_underflows_after_five_seconds =
            playback_underflows_after_five_seconds.unwrap_or(playback_metrics.queue_underflows);
        let playback_steady_state_underflows = playback_metrics
            .queue_underflows
            .saturating_sub(playback_underflows_after_five_seconds);
        assert_eq!(
            playback_steady_state_underflows, 0,
            "playback queue should not underflow after the 5-second warmup"
        );
        let display = share
            .screen()
            .native()
            .display()
            .expect("capture target should be a display");
        let display_id = display.display_id;
        let display_width_pixels = display.width_pixels;
        let display_height_pixels = display.height_pixels;
        assert!(screen_metrics.frames_complete >= 3);
        assert!(camera_frames_consumed > 0);
        assert_eq!(camera_metrics.frames_rejected, 0);
        assert_eq!(camera_metrics.timestamp_fallbacks, 0);
        assert_eq!(camera_metrics.deferred_release_overflows, 0);
        assert_eq!(camera_metrics.queue.dropped_oldest, 0);
        assert!(microphone_metrics.blocks_queued > 0);
        assert!(!microphone_metrics.permission_revoked);
        assert_eq!(microphone_metrics.timestamp_fallbacks, 0);
        assert_eq!(microphone_metrics.queue_overflows, 0);
        assert_eq!(microphone_metrics.buffer_starvations, 0);
        assert_eq!(microphone_metrics.render_failures, 0);
        assert!(microphone_sample_count > 0);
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
        assert!(timestamps_overlap(
            &microphone_timestamps,
            &screen_timestamps
        ));
        assert!(timestamps_overlap(&camera_timestamps, &screen_timestamps));

        let (median_nearest_skew_ms, p95_nearest_skew_ms) =
            nearest_timestamp_skew_ms(&audio_timestamps, &screen_timestamps);
        let (camera_screen_skew_median_ms, camera_screen_skew_p95_ms) =
            nearest_timestamp_skew_ms(&camera_timestamps, &screen_timestamps);
        let (microphone_screen_skew_median_ms, microphone_screen_skew_p95_ms) =
            nearest_timestamp_skew_ms(&microphone_timestamps, &screen_timestamps);
        let microphone_rms = (microphone_sum_squared / microphone_sample_count as f64).sqrt();

        playback.stop().expect("playback should stop cleanly");
        share
            .stop()
            .expect("screen and system-audio adapters should both stop cleanly");
        share
            .stop()
            .expect("combined stop should be idempotent after successful cleanup");
        microphone
            .stop()
            .expect("microphone AudioUnit should stop cleanly");
        camera_capture
            .stop()
            .expect("AVFoundation camera should stop cleanly");

        let cycle_elapsed_seconds = cycle_started.elapsed().as_secs_f64();
        let process_usage_end = read_process_usage();
        let cpu_seconds = (process_usage_end.user_seconds - process_usage_start.user_seconds)
            .max(0.0)
            + (process_usage_end.system_seconds - process_usage_start.system_seconds).max(0.0);
        let process_cpu_one_core_percent =
            cpu_seconds / cycle_elapsed_seconds.max(f64::EPSILON) * 100.0;
        let rss_high_water_delta_bytes = process_usage_end
            .max_rss_bytes
            .saturating_sub(process_usage_start.max_rss_bytes);
        let screen_received_fps =
            screen_metrics.frames_received as f64 / measurement_elapsed_seconds.max(f64::EPSILON);
        let screen_complete_fps =
            screen_metrics.frames_complete as f64 / measurement_elapsed_seconds.max(f64::EPSILON);
        cycle_reports.push(format!(
            "{{\"cycle\":{cycle},\"measurement_duration_ms\":{},\"cycle_duration_ms\":{},\"camera_name\":{:?},\"camera_unique_id\":{:?},\"camera_frames_consumed\":{camera_frames_consumed},\"camera_frames_received\":{},\"camera_dropped_oldest\":{},\"camera_deferred_release_overflows\":{},\"microphone_blocks\":{},\"microphone_frames\":{},\"microphone_sample_rate_hz\":{},\"microphone_channels\":{},\"microphone_peak\":{microphone_peak:.6},\"microphone_rms\":{microphone_rms:.6},\"camera_screen_skew_median_ms\":{camera_screen_skew_median_ms:.3},\"camera_screen_skew_p95_ms\":{camera_screen_skew_p95_ms:.3},\"microphone_screen_skew_median_ms\":{microphone_screen_skew_median_ms:.3},\"microphone_screen_skew_p95_ms\":{microphone_screen_skew_p95_ms:.3},\"display_id\":{},\"display_width_pixels\":{},\"display_height_pixels\":{},\"capture_sample_rate_hz\":{},\"capture_channels\":{},\"playback_sample_rate_hz\":{},\"playback_channels\":{},\"format_conversion_blocks\":{converted_blocks},\"screen_samples_received\":{},\"screen_complete_frames\":{},\"screen_received_fps\":{screen_received_fps:.3},\"screen_complete_fps\":{screen_complete_fps:.3},\"system_audio_blocks\":{},\"tone_peak\":{captured_peak:.6},\"audible_tone_duration_ms\":{},\"nearest_stream_skew_median_ms\":{median_nearest_skew_ms:.3},\"nearest_stream_skew_p95_ms\":{p95_nearest_skew_ms:.3},\"screen_clock\":\"host_monotonic_nanoseconds\",\"audio_clock\":\"host_monotonic_nanoseconds\",\"camera_timestamp_fallbacks\":{},\"microphone_timestamp_fallbacks\":{},\"screen_timestamp_fallbacks\":{},\"audio_timestamp_fallbacks\":{},\"camera_rejected\":{},\"microphone_queue_overflows\":{},\"microphone_buffer_starvations\":{},\"microphone_render_failures\":{},\"screen_dropped_oldest\":{},\"screen_rejected\":{},\"audio_queue_overflows\":{},\"audio_buffer_starvations\":{},\"audio_render_failures\":{},\"playback_frames_from_queue\":{},\"playback_queue_underflows\":{},\"playback_underflows_after_five_seconds\":{playback_underflows_after_five_seconds},\"playback_steady_state_underflows\":{playback_steady_state_underflows},\"playback_queue_overflows\":{},\"playback_buffer_starvations\":{},\"process_cpu_one_core_percent\":{process_cpu_one_core_percent:.3},\"rss_high_water_start_bytes\":{},\"rss_high_water_end_bytes\":{},\"rss_high_water_delta_bytes\":{rss_high_water_delta_bytes},\"stop\":\"clean\"}}",
            measurement_elapsed_seconds.mul_add(1000.0, 0.0) as u64,
            cycle_elapsed_seconds.mul_add(1000.0, 0.0) as u64,
            camera.name,
            camera.unique_id,
            camera_metrics.frames_received,
            camera_metrics.queue.dropped_oldest,
            camera_metrics.deferred_release_overflows,
            microphone_metrics.blocks_queued,
            microphone_metrics.frames_rendered,
            microphone_format.sample_rate_hz(),
            microphone_format.channels(),
            display_id,
            display_width_pixels,
            display_height_pixels,
            capture_format.sample_rate_hz(),
            capture_format.channels(),
            playback_format.sample_rate_hz(),
            playback_format.channels(),
            screen_metrics.frames_received,
            screen_metrics.frames_complete,
            capture_metrics.blocks_queued,
            AUDIBLE_TONE_DURATION.as_millis(),
            screen_metrics.timestamp_fallbacks,
            capture_metrics.timestamp_fallbacks,
            screen_metrics.queue.dropped_oldest,
            screen_metrics.frames_rejected,
            capture_metrics.queue_overflows,
            capture_metrics.buffer_starvations,
            capture_metrics.render_failures,
            playback_metrics.frames_from_queue,
            playback_metrics.queue_underflows,
            playback_metrics.queue_overflows,
            playback_metrics.buffer_starvations,
            camera_metrics.timestamp_fallbacks,
            microphone_metrics.timestamp_fallbacks,
            screen_metrics.timestamp_fallbacks,
            capture_metrics.timestamp_fallbacks,
            camera_metrics.frames_rejected,
            microphone_metrics.queue_overflows,
            microphone_metrics.buffer_starvations,
            microphone_metrics.render_failures,
            screen_metrics.queue.dropped_oldest,
            screen_metrics.frames_rejected,
            capture_metrics.queue_overflows,
            capture_metrics.buffer_starvations,
            capture_metrics.render_failures,
            playback_metrics.frames_from_queue,
            playback_metrics.queue_underflows,
            playback_metrics.queue_overflows,
            playback_metrics.buffer_starvations,
            process_usage_start.max_rss_bytes,
            process_usage_end.max_rss_bytes,
        ));
    }

    println!(
        "{{\"schema\":\"superiorteams.native-media-engine.concurrent-macos-media.v1\",\"result\":\"passed\",\"camera\":{{\"name\":{:?},\"unique_id\":{:?}}},\"cycles\":[{}]}}",
        camera.name,
        camera.unique_id,
        cycle_reports.join(",")
    );
}

fn start_camera_capture(
    camera: &MacCameraDeviceInfo,
) -> (
    MacCameraCapture,
    superiorteams_media_core::frame::VideoFrame,
) {
    support::retry_device_until_signal(
        "AVFoundation external camera",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || MacCameraCapture::start_with_unique_id(camera.unique_id.clone(), 8),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(frame) = capture.try_next_frame() {
                    return Some(frame);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        },
        MacCameraCapture::stop,
        |error| {
            matches!(
                error,
                MacCameraCaptureError::CameraDiscovery(_)
                    | MacCameraCaptureError::NoCamera
                    | MacCameraCaptureError::DeviceIdNotFound(_)
                    | MacCameraCaptureError::DeviceInput(_)
                    | MacCameraCaptureError::SessionDidNotStart
                    | MacCameraCaptureError::WorkerDisconnected
            )
        },
    )
    .expect("external camera startup and first frame retry for up to five seconds")
}

fn start_microphone_capture() -> (MacAudioCapture, superiorteams_media_platform::MacAudioBlock) {
    support::retry_device_until_signal(
        "CoreAudio default microphone input",
        support::SignalRetryPolicy::for_device(Duration::from_secs(1)),
        || MacAudioCapture::start_default(MacAudioCaptureConfig::new(8, 4096).unwrap()),
        |capture, timeout| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(block) = capture.try_next_block() {
                    return Some(block);
                }
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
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
    .expect("microphone startup and first block retry for up to five seconds")
}

#[allow(clippy::too_many_arguments)]
fn record_microphone_block(
    block: superiorteams_media_platform::MacAudioBlock,
    expected_format: superiorteams_media_core::audio::AudioFormat,
    last_sequence: &mut u64,
    last_timestamp: &mut u64,
    timestamps: &mut Vec<u64>,
    peak: &mut f64,
    sum_squared: &mut f64,
    sample_count: &mut u64,
) {
    let metadata = block.metadata();
    assert_eq!(metadata.format, expected_format);
    assert!(metadata.sequence > *last_sequence);
    assert!(metadata.timestamp_ns > *last_timestamp);
    assert!(metadata.frames_per_channel > 0);
    *last_sequence = metadata.sequence;
    *last_timestamp = metadata.timestamp_ns;
    timestamps.push(metadata.timestamp_ns);
    for sample in block.samples() {
        let sample = f64::from(*sample);
        *peak = peak.max(sample.abs());
        *sum_squared = sample.mul_add(sample, *sum_squared);
        *sample_count += 1;
    }
}

fn last_camera_timestamp(timestamps: &[u64]) -> u64 {
    *timestamps
        .last()
        .expect("initial external camera frame timestamp was recorded")
}

fn submit_tone_or_silence_block(
    playback: &mut superiorteams_media_application::ManagedMediaSession<
        superiorteams_media_platform::MacAudioPlayback,
    >,
    phase_frame: &mut u64,
    format: superiorteams_media_core::audio::AudioFormat,
    channels: usize,
    tone_enabled: bool,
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
        let sample = if tone_enabled {
            phase.sin() as f32 * 0.03
        } else {
            0.0
        };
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

#[derive(Clone, Copy)]
struct ProcessUsage {
    user_seconds: f64,
    system_seconds: f64,
    max_rss_bytes: u64,
}

fn read_process_usage() -> ProcessUsage {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage initializes the writable structure for RUSAGE_SELF.
    let result = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    assert_eq!(result, 0, "getrusage should report process CPU and RSS");
    // SAFETY: the successful getrusage call initialized the complete struct.
    let usage = unsafe { usage.assume_init() };
    let seconds = |time: libc::timeval| time.tv_sec as f64 + (time.tv_usec as f64 / 1_000_000.0);
    ProcessUsage {
        user_seconds: seconds(usage.ru_utime),
        system_seconds: seconds(usage.ru_stime),
        max_rss_bytes: usage.ru_maxrss.max(0) as u64,
    }
}
