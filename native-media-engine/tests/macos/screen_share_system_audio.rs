#![cfg(target_os = "macos")]

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use objc2_core_audio::{AudioConvertHostTimeToNanos, AudioGetCurrentHostTime};
use objc2_core_graphics::CGDisplayIsBuiltin;
use superiorteams_media_application::{AudioService, ScreenSharingService, VideoService};
use superiorteams_media_core::{
    audio::AudioFormatConverter,
    frame::{NativeResourceKind, PixelFormat, VideoFrame},
};
use superiorteams_media_platform::{
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError, MacAudioDirection,
    MacAudioPlaybackConfig, MacCameraCapture, MacCameraCaptureError, MacCameraDeviceInfo,
    MacCameraFormatRequest, MacMetalFrameImporter, MacMetalVideoProcessor, MacMetalVideoSubmission,
    MacMetalYuvConversion, MacScreenCaptureConfig, MacScreenCaptureRequest,
    MacTimestampClockDomain, NativePlatformAdapters, discover_audio_devices, discover_cameras,
    discover_screen_displays, screen_capture_access_granted,
};

#[path = "support.rs"]
#[allow(dead_code)]
mod support;

const CHILD_MARKER: &str = "SUPERIORTEAMS_SCREEN_SHARE_SYSTEM_AUDIO_CHILD";
const DISPLAY_HOTPLUG_CHILD_MARKER: &str = "SUPERIORTEAMS_CONCURRENT_DISPLAY_HOTPLUG_CHILD";
const CYCLE_DURATION_ENV: &str = "SUPERIORTEAMS_CONCURRENT_MEDIA_CYCLE_SECONDS";
const EVIDENCE_PATH_ENV: &str = "SUPERIORTEAMS_CONCURRENT_MEDIA_EVIDENCE_PATH";
const DEFAULT_CYCLE_DURATION: Duration = Duration::from_secs(60);
const MAX_CYCLE_DURATION_SECONDS: u64 = 1800;
const AUDIBLE_TONE_DURATION: Duration = Duration::from_secs(2);
const MAX_GPU_BACKPRESSURE_RATIO: f64 = 0.001;
const MICROPHONE_CAPTURE_QUEUE_CAPACITY: usize = 16;
const DISPLAY_CHANGE_TIMEOUT: Duration = Duration::from_secs(180);
const SOURCE_LOSS_SETTLE: Duration = Duration::from_secs(2);

#[test]
#[ignore = "requires an authorized external camera, microphone, Screen Recording and system-audio permissions, a shareable display and output device; runs concurrent headless AV streams and emits a low-level 440 Hz tone for 2 seconds per cycle"]
fn concurrent_camera_microphone_screen_and_system_audio_recover() {
    if support::is_supervised_test_child(CHILD_MARKER) {
        run_assertions();
    } else {
        let cycle_duration = configured_cycle_duration();
        let timeout_seconds = cycle_duration
            .as_secs()
            .saturating_mul(2)
            .saturating_add(120)
            .max(240);
        support::run_ignored_hardware_test_with_timeout(
            "concurrent_camera_microphone_screen_and_system_audio_recover",
            CHILD_MARKER,
            Duration::from_secs(timeout_seconds),
        );
    }
}

#[test]
#[ignore = "requires camera, microphone, Screen Recording and system-audio permissions; disconnect and reconnects the lowest-resolution external display while the other media streams remain active"]
fn concurrent_media_recovers_after_lowest_resolution_display_hotplug() {
    if support::is_supervised_test_child(DISPLAY_HOTPLUG_CHILD_MARKER) {
        run_display_hotplug_assertions();
    } else {
        support::run_interactive_hardware_test_with_timeout(
            "concurrent_media_recovers_after_lowest_resolution_display_hotplug",
            DISPLAY_HOTPLUG_CHILD_MARKER,
            Duration::from_secs(600),
        );
    }
}

fn run_assertions() {
    let cycle_duration = configured_cycle_duration();
    let adapters = NativePlatformAdapters;
    let screen_service = ScreenSharingService::new(adapters, ());
    let audio_service = AudioService::new(adapters, adapters, adapters);
    let video_service = VideoService::new(adapters, adapters, adapters, adapters);
    let frame_importer = video_service
        .open_frame_importer()
        .expect("Metal frame importer should initialize");
    let video_processor = video_service
        .open_processor()
        .expect("Metal video processor should initialize");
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
    let audio_devices = discover_audio_devices().expect("CoreAudio inventory should complete");
    let default_microphone = audio_devices
        .iter()
        .find(|device| device.direction == MacAudioDirection::Input && device.is_default)
        .expect("CoreAudio should report the default microphone");
    let default_output = audio_devices
        .iter()
        .find(|device| device.direction == MacAudioDirection::Output && device.is_default)
        .expect("CoreAudio should report the default playback device");
    println!(
        "MACOS_CONCURRENT_MEDIA_CAMERA name={:?} unique_id={:?}",
        camera.name, camera.unique_id
    );
    println!(
        "MACOS_CONCURRENT_MEDIA_AUDIO_DEFAULTS microphone={:?}/{} playback={:?}/{}",
        default_microphone.name,
        default_microphone.device_id,
        default_output.name,
        default_output.device_id
    );
    let mut cycle_reports = Vec::new();

    // A complete stop/reopen cycle verifies simultaneous device ownership,
    // CoreAudio process-tap/aggregate cleanup and ScreenCaptureKit recovery.
    for cycle in 0..2 {
        let metal_dispatches_before_cycle = video_processor.metrics().compute_dispatches_encoded;
        let mut metal_gpu_execution_ms = Vec::new();
        let mut metal_submissions =
            VecDeque::<(MacMetalVideoSubmission, (u32, u32))>::with_capacity(3);
        let mut metal_gpu_backpressure_frames = 0_u64;
        let process_usage_start = read_process_usage();
        let cycle_started = Instant::now();
        // Pin the chosen output format/device before creating the aggregate
        // process tap, which may cause CoreAudio to refresh device routes.
        let mut playback = audio_service
            .start_playback("screen-audio-tone", MacAudioPlaybackConfig::default())
            .expect("default CoreAudio playback should start");
        // Start camera and microphone before ScreenCaptureKit/process tap, so
        // their queues are ready to be drained as soon as screen sharing starts.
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
        assert_eq!(first_camera_metadata.format.pixel_format, PixelFormat::Nv12);
        assert_eq!(first_camera_metadata.format.width, 1920);
        assert_eq!(first_camera_metadata.format.height, 1080);
        assert_eq!(
            first_camera_frame.native_resource_kind(),
            Some(NativeResourceKind::GpuSurface)
        );
        assert!(first_camera_frame.cpu_bytes().is_none());
        submit_native_frame_on_metal(
            &video_service,
            &frame_importer,
            &video_processor,
            &first_camera_frame,
            &mut metal_submissions,
            &mut metal_gpu_execution_ms,
            &mut metal_gpu_backpressure_frames,
        );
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

        let deadline = Instant::now() + cycle_duration;
        let tone_deadline = Instant::now() + AUDIBLE_TONE_DURATION;
        let mut phase_frame = 0_u64;
        let mut captured_peak = 0.0_f32;
        let mut converted_blocks = 0_u64;
        let mut audio_timestamps = Vec::new();
        let mut screen_timestamps = Vec::new();
        let microphone_format = microphone.format();
        let mut microphone_timestamps = Vec::new();
        let mut camera_delivery_latency_ms = Vec::new();
        let mut screen_delivery_latency_ms = Vec::new();
        let mut microphone_delivery_latency_ms = Vec::new();
        let mut system_audio_delivery_latency_ms = Vec::new();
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
        let mut next_queue_metrics_sample = Instant::now();
        let mut camera_queue_depth_peak = 0_usize;
        let mut screen_queue_depth_peak = 0_usize;
        let mut microphone_queue_depth_peak = 0_usize;
        let mut system_audio_queue_depth_peak = 0_usize;
        let mut playback_queue_depth_peak = 0_usize;
        let mut playback_underflows_after_five_seconds = None;

        // Attribute replacements during sequential adapter startup separately
        // from drops while all five streams are being consumed concurrently.
        let camera_drops_before_measurement = camera_capture.metrics().queue.dropped_oldest;
        let camera_frames_before_measurement = camera_frames_consumed;
        let microphone_metrics_before_measurement = microphone.metrics();
        let microphone_blocks_before_measurement =
            microphone_metrics_before_measurement.blocks_queued;
        let capture_metrics_before_measurement = share.system_audio().metrics();
        let measurement_started = Instant::now();
        while Instant::now() < deadline {
            let playback_state = playback.metrics();
            let now = Instant::now();
            if now >= next_queue_metrics_sample {
                camera_queue_depth_peak =
                    camera_queue_depth_peak.max(camera_capture.metrics().queue.queued);
                screen_queue_depth_peak =
                    screen_queue_depth_peak.max(share.screen().metrics().queue.queued);
                microphone_queue_depth_peak =
                    microphone_queue_depth_peak.max(microphone.metrics().queued_blocks);
                system_audio_queue_depth_peak =
                    system_audio_queue_depth_peak.max(share.system_audio().metrics().queued_blocks);
                playback_queue_depth_peak =
                    playback_queue_depth_peak.max(playback_state.queued_blocks);
                next_queue_metrics_sample = now + Duration::from_millis(10);
            }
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

            // Release bounded realtime microphone buffers before any frame
            // import/submission work, so GPU bookkeeping cannot consume the
            // callback pool's scheduling headroom.
            while let Some(block) = microphone.try_next_block() {
                microphone_delivery_latency_ms
                    .push(delivery_latency_ms(block.metadata().timestamp_ns));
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

            // Drain the camera's lower-capacity queue first so screen frame
            // bookkeeping cannot cause avoidable live-camera replacements.
            // Retain only the freshest frame for this GPU submission point;
            // submitting stale queued frames would fill the bounded Metal
            // in-flight window and add latency to the live streams.
            let mut latest_camera_frame = None;
            while let Some(frame) = camera_capture.try_next_frame() {
                let metadata = frame.metadata();
                camera_delivery_latency_ms.push(delivery_latency_ms(metadata.timestamp_ns));
                assert!(metadata.timestamp_ns > last_camera_timestamp(&camera_timestamps));
                assert!(metadata.sequence > last_camera_sequence);
                assert_eq!(metadata.format.pixel_format, PixelFormat::Nv12);
                assert_eq!(
                    frame.native_resource_kind(),
                    Some(NativeResourceKind::GpuSurface)
                );
                assert!(frame.cpu_bytes().is_none());
                last_camera_sequence = metadata.sequence;
                camera_frames_consumed += 1;
                camera_timestamps.push(metadata.timestamp_ns);
                latest_camera_frame = Some(frame);
            }
            if let Some(frame) = latest_camera_frame {
                submit_native_frame_on_metal(
                    &video_service,
                    &frame_importer,
                    &video_processor,
                    &frame,
                    &mut metal_submissions,
                    &mut metal_gpu_execution_ms,
                    &mut metal_gpu_backpressure_frames,
                );
            }

            let mut latest_screen_frame = None;
            while let Some(frame) = share
                .try_next_screen_frame()
                .expect("ScreenCaptureKit stream should remain healthy")
            {
                assert_eq!(frame.metadata().format.pixel_format, PixelFormat::Nv12);
                let timestamp = frame.metadata().timestamp_ns;
                screen_delivery_latency_ms.push(delivery_latency_ms(timestamp));
                assert!(timestamp > 0);
                assert!(timestamp > last_screen_timestamp);
                assert_eq!(
                    frame.native_resource_kind(),
                    Some(NativeResourceKind::GpuSurface)
                );
                assert!(frame.cpu_bytes().is_none());
                last_screen_timestamp = timestamp;
                screen_timestamps.push(timestamp);
                latest_screen_frame = Some(frame);
            }
            if let Some(frame) = latest_screen_frame {
                submit_native_frame_on_metal(
                    &video_service,
                    &frame_importer,
                    &video_processor,
                    &frame,
                    &mut metal_submissions,
                    &mut metal_gpu_execution_ms,
                    &mut metal_gpu_backpressure_frames,
                );
            }

            while let Some(block) = share.try_next_system_audio_block() {
                let metadata = block.metadata();
                system_audio_delivery_latency_ms.push(delivery_latency_ms(metadata.timestamp_ns));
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
        let camera_drops_during_measurement = camera_metrics
            .queue
            .dropped_oldest
            .saturating_sub(camera_drops_before_measurement);
        let camera_frames_during_measurement =
            camera_frames_consumed.saturating_sub(camera_frames_before_measurement);
        let microphone_blocks_during_measurement = microphone_metrics
            .blocks_queued
            .saturating_sub(microphone_blocks_before_measurement);
        let capture_queue_overflows_during_measurement = capture_metrics
            .queue_overflows
            .saturating_sub(capture_metrics_before_measurement.queue_overflows);
        let capture_buffer_starvations_during_measurement = capture_metrics
            .buffer_starvations
            .saturating_sub(capture_metrics_before_measurement.buffer_starvations);
        let microphone_starvations_during_measurement = microphone_metrics
            .buffer_starvations
            .saturating_sub(microphone_metrics_before_measurement.buffer_starvations);
        let microphone_overflows_during_measurement = microphone_metrics
            .queue_overflows
            .saturating_sub(microphone_metrics_before_measurement.queue_overflows);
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
        assert!(camera_frames_during_measurement > 0);
        assert_eq!(camera_metrics.frames_rejected, 0);
        assert_eq!(camera_metrics.timestamp_fallbacks, 0);
        assert_eq!(camera_metrics.deferred_release_overflows, 0);
        assert_eq!(
            camera_drops_during_measurement, 0,
            "camera frames were replaced while the streams were measured concurrently: {camera_metrics:?}; consumed={camera_frames_consumed}"
        );
        assert!(microphone_metrics.blocks_queued > 0);
        assert!(!microphone_metrics.permission_revoked);
        assert_eq!(microphone_metrics.timestamp_fallbacks, 0);
        assert_eq!(microphone_overflows_during_measurement, 0);
        assert_eq!(
            microphone_starvations_during_measurement, 0,
            "microphone pool starved during the concurrent measurement: {microphone_metrics:?}"
        );
        assert_eq!(microphone_metrics.render_failures, 0);
        assert!(microphone_blocks_during_measurement > 0);
        assert!(microphone_sample_count > 0);
        assert!(screen_metrics.synchronization_clock_available);
        assert_eq!(screen_metrics.timestamp_fallbacks, 0);
        assert_eq!(screen_metrics.frames_rejected, 0);
        assert_eq!(screen_metrics.queue.dropped_oldest, 0);
        assert!(capture_metrics.blocks_queued > 0);
        assert_eq!(capture_metrics.timestamp_fallbacks, 0);
        assert_eq!(capture_queue_overflows_during_measurement, 0);
        assert_eq!(capture_buffer_starvations_during_measurement, 0);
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
        finish_metal_submissions(&mut metal_submissions, &mut metal_gpu_execution_ms);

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
        let camera_fps =
            camera_frames_during_measurement as f64 / measurement_elapsed_seconds.max(f64::EPSILON);
        let metal_metrics = video_processor.metrics();
        let metal_dispatches_during_cycle = metal_metrics
            .compute_dispatches_encoded
            .saturating_sub(metal_dispatches_before_cycle);
        assert_eq!(metal_metrics.frames_in_flight, 0);
        assert_eq!(
            metal_dispatches_during_cycle as usize,
            metal_gpu_execution_ms.len(),
            "each Metal compute dispatch should finish and report GPU timing"
        );
        let gpu_submission_attempts =
            metal_dispatches_during_cycle.saturating_add(metal_gpu_backpressure_frames);
        let permitted_gpu_backpressure = if gpu_submission_attempts == 0 {
            0
        } else {
            ((gpu_submission_attempts as f64 * MAX_GPU_BACKPRESSURE_RATIO).ceil() as u64).max(1)
        };
        assert!(
            metal_gpu_backpressure_frames <= permitted_gpu_backpressure,
            "Metal backpressure exceeded {:.3}% of submissions: dropped={} attempted={gpu_submission_attempts}",
            MAX_GPU_BACKPRESSURE_RATIO * 100.0,
            metal_gpu_backpressure_frames,
        );
        let (metal_gpu_p50_ms, metal_gpu_p95_ms, metal_gpu_max_ms) =
            timing_percentiles(&metal_gpu_execution_ms);
        let (
            camera_delivery_p50_ms,
            camera_delivery_p95_ms,
            camera_delivery_p99_ms,
            camera_delivery_max_ms,
        ) = distribution_percentiles(&camera_delivery_latency_ms);
        let (
            screen_delivery_p50_ms,
            screen_delivery_p95_ms,
            screen_delivery_p99_ms,
            screen_delivery_max_ms,
        ) = distribution_percentiles(&screen_delivery_latency_ms);
        let (
            microphone_delivery_p50_ms,
            microphone_delivery_p95_ms,
            microphone_delivery_p99_ms,
            microphone_delivery_max_ms,
        ) = distribution_percentiles(&microphone_delivery_latency_ms);
        let (
            system_audio_delivery_p50_ms,
            system_audio_delivery_p95_ms,
            system_audio_delivery_p99_ms,
            system_audio_delivery_max_ms,
        ) = distribution_percentiles(&system_audio_delivery_latency_ms);
        let screen_callback_p50_ns = screen_metrics.callback_duration_p50_ns;
        let screen_callback_p95_ns = screen_metrics.callback_duration_p95_ns;
        let screen_callback_p99_ns = screen_metrics.callback_duration_p99_ns;
        let screen_callback_max_ns = screen_metrics.callback_duration_max_ns;
        let microphone_callback_p50_ns = microphone_metrics.callback_duration_p50_ns;
        let microphone_callback_p95_ns = microphone_metrics.callback_duration_p95_ns;
        let microphone_callback_p99_ns = microphone_metrics.callback_duration_p99_ns;
        let microphone_callback_max_ns = microphone_metrics.callback_duration_max_ns;
        let system_audio_callback_p50_ns = capture_metrics.callback_duration_p50_ns;
        let system_audio_callback_p95_ns = capture_metrics.callback_duration_p95_ns;
        let system_audio_callback_p99_ns = capture_metrics.callback_duration_p99_ns;
        let system_audio_callback_max_ns = capture_metrics.callback_duration_max_ns;
        let playback_callback_p50_ns = playback_metrics.callback_duration_p50_ns;
        let playback_callback_p95_ns = playback_metrics.callback_duration_p95_ns;
        let playback_callback_p99_ns = playback_metrics.callback_duration_p99_ns;
        let playback_callback_max_ns = playback_metrics.callback_duration_max_ns;
        cycle_reports.push(format!(
            "{{\"cycle\":{cycle},\"measurement_duration_ms\":{},\"cycle_duration_ms\":{},\"camera_name\":{:?},\"camera_unique_id\":{:?},\"camera_frames_consumed\":{camera_frames_consumed},\"camera_frames_during_measurement\":{camera_frames_during_measurement},\"camera_fps_during_measurement\":{camera_fps:.3},\"camera_frames_received\":{},\"camera_dropped_oldest_before_measurement\":{camera_drops_before_measurement},\"camera_dropped_oldest_during_measurement\":{camera_drops_during_measurement},\"camera_dropped_oldest_total\":{},\"camera_deferred_release_overflows\":{},\"microphone_blocks\":{},\"microphone_blocks_during_measurement\":{microphone_blocks_during_measurement},\"microphone_frames\":{},\"microphone_sample_rate_hz\":{},\"microphone_channels\":{},\"microphone_queue_capacity\":{},\"microphone_peak\":{microphone_peak:.6},\"microphone_rms\":{microphone_rms:.6},\"microphone_starvations_before_measurement\":{},\"microphone_starvations_during_measurement\":{microphone_starvations_during_measurement},\"microphone_overflows_before_measurement\":{},\"microphone_overflows_during_measurement\":{microphone_overflows_during_measurement},\"camera_screen_skew_median_ms\":{camera_screen_skew_median_ms:.3},\"camera_screen_skew_p95_ms\":{camera_screen_skew_p95_ms:.3},\"microphone_screen_skew_median_ms\":{microphone_screen_skew_median_ms:.3},\"microphone_screen_skew_p95_ms\":{microphone_screen_skew_p95_ms:.3},\"display_id\":{},\"display_width_pixels\":{},\"display_height_pixels\":{},\"camera_queue_capacity\":{},\"camera_queue_depth_peak_sampled\":{camera_queue_depth_peak},\"screen_queue_capacity\":{},\"screen_queue_depth_peak_sampled\":{screen_queue_depth_peak},\"microphone_queue_depth_peak_sampled\":{microphone_queue_depth_peak},\"system_audio_queue_capacity\":{},\"system_audio_queue_depth_peak_sampled\":{system_audio_queue_depth_peak},\"playback_queue_depth_peak_sampled\":{playback_queue_depth_peak},\"capture_sample_rate_hz\":{},\"capture_channels\":{},\"playback_sample_rate_hz\":{},\"playback_channels\":{},\"format_conversion_blocks\":{converted_blocks},\"screen_samples_received\":{},\"screen_complete_frames\":{},\"screen_received_fps\":{screen_received_fps:.3},\"screen_complete_fps\":{screen_complete_fps:.3},\"camera_delivery_latency_p50_ms\":{camera_delivery_p50_ms:.3},\"camera_delivery_latency_p95_ms\":{camera_delivery_p95_ms:.3},\"camera_delivery_latency_p99_ms\":{camera_delivery_p99_ms:.3},\"camera_delivery_latency_max_ms\":{camera_delivery_max_ms:.3},\"screen_delivery_latency_p50_ms\":{screen_delivery_p50_ms:.3},\"screen_delivery_latency_p95_ms\":{screen_delivery_p95_ms:.3},\"screen_delivery_latency_p99_ms\":{screen_delivery_p99_ms:.3},\"screen_delivery_latency_max_ms\":{screen_delivery_max_ms:.3},\"microphone_delivery_latency_p50_ms\":{microphone_delivery_p50_ms:.3},\"microphone_delivery_latency_p95_ms\":{microphone_delivery_p95_ms:.3},\"microphone_delivery_latency_p99_ms\":{microphone_delivery_p99_ms:.3},\"microphone_delivery_latency_max_ms\":{microphone_delivery_max_ms:.3},\"system_audio_delivery_latency_p50_ms\":{system_audio_delivery_p50_ms:.3},\"system_audio_delivery_latency_p95_ms\":{system_audio_delivery_p95_ms:.3},\"system_audio_delivery_latency_p99_ms\":{system_audio_delivery_p99_ms:.3},\"system_audio_delivery_latency_max_ms\":{system_audio_delivery_max_ms:.3},\"system_audio_blocks\":{},\"tone_peak\":{captured_peak:.6},\"audible_tone_duration_ms\":{},\"nearest_stream_skew_median_ms\":{median_nearest_skew_ms:.3},\"nearest_stream_skew_p95_ms\":{p95_nearest_skew_ms:.3},\"metal_compute_dispatches\":{metal_dispatches_during_cycle},\"metal_gpu_timing_samples\":{},\"metal_gpu_backpressure_frames\":{metal_gpu_backpressure_frames},\"metal_gpu_p50_ms\":{metal_gpu_p50_ms:.4},\"metal_gpu_p95_ms\":{metal_gpu_p95_ms:.4},\"metal_gpu_max_ms\":{metal_gpu_max_ms:.4},\"screen_clock\":\"host_monotonic_nanoseconds\",\"audio_clock\":\"host_monotonic_nanoseconds\",\"callback_timing_bucket_width_ns\":1000,\"screen_callback_samples\":{},\"screen_callback_p50_ns\":{screen_callback_p50_ns},\"screen_callback_p95_ns\":{screen_callback_p95_ns},\"screen_callback_p99_ns\":{screen_callback_p99_ns},\"screen_callback_max_ns\":{screen_callback_max_ns},\"microphone_callback_samples\":{},\"microphone_callback_p50_ns\":{microphone_callback_p50_ns},\"microphone_callback_p95_ns\":{microphone_callback_p95_ns},\"microphone_callback_p99_ns\":{microphone_callback_p99_ns},\"microphone_callback_max_ns\":{microphone_callback_max_ns},\"system_audio_callback_samples\":{},\"system_audio_callback_p50_ns\":{system_audio_callback_p50_ns},\"system_audio_callback_p95_ns\":{system_audio_callback_p95_ns},\"system_audio_callback_p99_ns\":{system_audio_callback_p99_ns},\"system_audio_callback_max_ns\":{system_audio_callback_max_ns},\"playback_callback_samples\":{},\"playback_callback_p50_ns\":{playback_callback_p50_ns},\"playback_callback_p95_ns\":{playback_callback_p95_ns},\"playback_callback_p99_ns\":{playback_callback_p99_ns},\"playback_callback_max_ns\":{playback_callback_max_ns},\"camera_timestamp_fallbacks\":{},\"microphone_timestamp_fallbacks\":{},\"screen_timestamp_fallbacks\":{},\"audio_timestamp_fallbacks\":{},\"camera_rejected\":{},\"microphone_render_failures\":{},\"screen_dropped_oldest\":{},\"screen_rejected\":{},\"audio_queue_overflows_during_measurement\":{},\"audio_buffer_starvations_during_measurement\":{},\"audio_render_failures\":{},\"playback_frames_from_queue\":{},\"playback_queue_underflows\":{},\"playback_underflows_after_five_seconds\":{playback_underflows_after_five_seconds},\"playback_steady_state_underflows\":{playback_steady_state_underflows},\"playback_queue_overflows\":{},\"playback_buffer_starvations\":{},\"process_cpu_one_core_percent\":{process_cpu_one_core_percent:.3},\"rss_high_water_start_bytes\":{},\"rss_high_water_end_bytes\":{},\"rss_high_water_delta_bytes\":{rss_high_water_delta_bytes},\"stop\":\"clean\"}}",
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
            microphone_metrics.buffer_capacity,
            microphone_metrics_before_measurement.buffer_starvations,
            microphone_metrics_before_measurement.queue_overflows,
            display_id,
            display_width_pixels,
            display_height_pixels,
            camera_metrics.queue.capacity,
            screen_metrics.queue.capacity,
            capture_metrics.buffer_capacity,
            capture_format.sample_rate_hz(),
            capture_format.channels(),
            playback_format.sample_rate_hz(),
            playback_format.channels(),
            screen_metrics.frames_received,
            screen_metrics.frames_complete,
            capture_metrics.blocks_queued,
            AUDIBLE_TONE_DURATION.as_millis(),
            metal_gpu_execution_ms.len(),
            screen_metrics.callback_duration_samples,
            microphone_metrics.callback_duration_samples,
            capture_metrics.callback_duration_samples,
            playback_metrics.callback_duration_samples,
            camera_metrics.timestamp_fallbacks,
            microphone_metrics.timestamp_fallbacks,
            screen_metrics.timestamp_fallbacks,
            capture_metrics.timestamp_fallbacks,
            camera_metrics.frames_rejected,
            microphone_metrics.render_failures,
            screen_metrics.queue.dropped_oldest,
            screen_metrics.frames_rejected,
            capture_queue_overflows_during_measurement,
            capture_buffer_starvations_during_measurement,
            capture_metrics.render_failures,
            playback_metrics.frames_from_queue,
            playback_metrics.queue_underflows,
            playback_metrics.queue_overflows,
            playback_metrics.buffer_starvations,
            process_usage_start.max_rss_bytes,
            process_usage_end.max_rss_bytes,
        ));
        let report = format_concurrent_media_report(
            &camera.name,
            &camera.unique_id,
            &default_microphone.name,
            default_microphone.device_id,
            &default_output.name,
            default_output.device_id,
            &cycle_reports,
        );
        persist_concurrent_media_report(&report);
    }

    let report = format_concurrent_media_report(
        &camera.name,
        &camera.unique_id,
        &default_microphone.name,
        default_microphone.device_id,
        &default_output.name,
        default_output.device_id,
        &cycle_reports,
    );
    println!("{report}");
}

fn format_concurrent_media_report(
    camera_name: &str,
    camera_unique_id: &str,
    microphone_name: &str,
    microphone_id: impl std::fmt::Display,
    playback_name: &str,
    playback_id: impl std::fmt::Display,
    cycles: &[String],
) -> String {
    format!(
        "{{\"schema\":\"superiorteams.native-media-engine.concurrent-macos-media.v2\",\"result\":\"passed\",\"camera\":{{\"name\":{camera_name:?},\"unique_id\":{camera_unique_id:?}}},\"default_microphone\":{{\"name\":{microphone_name:?},\"device_id\":{microphone_id}}},\"default_playback\":{{\"name\":{playback_name:?},\"device_id\":{playback_id}}},\"cycles\":[{}]}}",
        cycles.join(",")
    )
}

fn persist_concurrent_media_report(report: &str) {
    if let Some(path) = std::env::var_os(EVIDENCE_PATH_ENV) {
        std::fs::write(&path, format!("{report}\n")).unwrap_or_else(|error| {
            panic!("failed to write concurrent media evidence to {path:?}: {error}")
        });
    }
}

fn run_display_hotplug_assertions() {
    assert!(screen_capture_access_granted());
    let adapters = NativePlatformAdapters;
    let screen_service = ScreenSharingService::new(adapters, ());
    let audio_service = AudioService::new(adapters, adapters, adapters);
    let displays = discover_screen_displays().expect("screen display inventory should succeed");
    assert!(
        displays
            .iter()
            .any(|display| CGDisplayIsBuiltin(display.display_id)),
        "keep the built-in Mac display online as the recovery surface"
    );
    let external_displays = displays
        .iter()
        .enumerate()
        .filter(|(_, display)| !CGDisplayIsBuiltin(display.display_id))
        .collect::<Vec<_>>();
    assert!(
        !external_displays.is_empty(),
        "connect at least one external display; the test selects the lowest-resolution external target"
    );
    let (target_index, target) = external_displays
        .into_iter()
        .min_by_key(|(_, display)| display.width_pixels.saturating_mul(display.height_pixels))
        .map(|(index, display)| (index, display.clone()))
        .expect("external display inventory should not be empty");

    let camera = discover_cameras()
        .expect("AVFoundation camera inventory should succeed")
        .into_iter()
        .find(|camera| {
            camera.connected
                && !camera.suspended
                && camera.external
                && camera.name.to_ascii_lowercase().contains("c920")
        })
        .expect("connect the authorized external Logitech C920");
    let mut playback = audio_service
        .start_playback("display-hotplug-audio", MacAudioPlaybackConfig::default())
        .expect("CoreAudio playback should start before capture routes");
    let (mut camera_capture, first_camera_frame) = start_camera_capture(&camera);
    let (mut microphone, first_microphone_block) = start_microphone_capture();
    let mut share = screen_service
        .start_capture_with_system_audio(
            &adapters,
            "concurrent-display-hotplug",
            MacScreenCaptureRequest::Display(
                target_index,
                MacScreenCaptureConfig::default().with_cursor_visible(true),
            ),
            MacAudioCaptureConfig::new(8, 4096).expect("bounded audio capture config"),
        )
        .unwrap_or_else(|error| panic!("concurrent screen/system-audio start failed: {error}"));

    assert_eq!(
        share.screen().native().timestamp_clock_domain(),
        MacTimestampClockDomain::HostClockNanoseconds
    );
    assert_eq!(
        share.system_audio().native().timestamp_clock_domain(),
        MacTimestampClockDomain::HostClockNanoseconds
    );
    assert_eq!(
        (
            first_camera_frame.metadata().format.width,
            first_camera_frame.metadata().format.height
        ),
        (1920, 1080),
        "the C920 hotplug recovery run expects its native NV12 1080p mode"
    );
    assert_eq!(
        first_camera_frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    assert!(first_camera_frame.cpu_bytes().is_none());
    assert!(first_microphone_block.metadata().frames_per_channel > 0);
    drop(first_camera_frame);
    drop(first_microphone_block);

    let first_screen_frame = wait_for_screen_frame(&mut share, Duration::from_secs(10));
    assert_eq!(
        (
            first_screen_frame.metadata().format.width,
            first_screen_frame.metadata().format.height
        ),
        (target.width_pixels as u32, target.height_pixels as u32)
    );
    assert_eq!(
        first_screen_frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    assert!(first_screen_frame.cpu_bytes().is_none());
    drop(first_screen_frame);

    let playback_format = playback.playback_format();
    let channels = usize::from(playback_format.channels());
    let mut playback_phase = 0_u64;
    let mut next_playback_submit = Instant::now();
    let playback_period = Duration::from_millis(10);
    let mut camera_frames = 1_u64;
    let mut microphone_blocks = 1_u64;
    let mut system_audio_blocks = 0_u64;
    let mut screen_error = None;
    let mut last_microphone_sequence = 0_u64;
    let mut last_audio_sequence = 0_u64;
    let mut last_inventory_check = Instant::now() - Duration::from_secs(1);

    eprintln!(
        "CONCURRENT_DISPLAY_HOTPLUG_READY display_id={} resolution={}x{}; disconnect this lowest-resolution external monitor now",
        target.display_id, target.width_pixels, target.height_pixels
    );
    let removal_deadline = Instant::now() + DISPLAY_CHANGE_TIMEOUT;
    let mut removed = false;
    while Instant::now() < removal_deadline {
        camera_frames += drain_camera_frames(&mut camera_capture);
        microphone_blocks +=
            drain_microphone_blocks(&mut microphone, &mut last_microphone_sequence);
        match share.try_next_screen_frame() {
            Ok(Some(frame)) => {
                assert_eq!(
                    frame.native_resource_kind(),
                    Some(NativeResourceKind::GpuSurface)
                );
                assert!(frame.cpu_bytes().is_none());
            }
            Ok(None) => {}
            Err(error) => screen_error = Some(error.to_string()),
        }
        while let Some(block) = share.try_next_system_audio_block() {
            assert!(block.metadata().sequence > last_audio_sequence);
            last_audio_sequence = block.metadata().sequence;
            system_audio_blocks += 1;
        }
        submit_silence_if_due(
            &mut playback,
            &mut playback_phase,
            playback_format,
            channels,
            playback_period,
            &mut next_playback_submit,
        );
        if Instant::now().duration_since(last_inventory_check) >= Duration::from_millis(500) {
            last_inventory_check = Instant::now();
            let current = discover_screen_displays()
                .expect("screen display inventory should remain queryable during hotplug");
            if !current
                .iter()
                .any(|display| display.display_id == target.display_id)
            {
                removed = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        removed,
        "selected smaller external display was not removed in time"
    );
    let camera_frames_at_removal = camera_frames;
    let microphone_blocks_at_removal = microphone_blocks;
    let system_audio_blocks_at_removal = system_audio_blocks;
    let screen_metrics_at_removal = share.screen().metrics();

    let settle_deadline = Instant::now() + SOURCE_LOSS_SETTLE;
    while Instant::now() < settle_deadline {
        camera_frames += drain_camera_frames(&mut camera_capture);
        microphone_blocks +=
            drain_microphone_blocks(&mut microphone, &mut last_microphone_sequence);
        match share.try_next_screen_frame() {
            Ok(Some(_frame)) => {}
            Ok(None) => {}
            Err(error) => screen_error = Some(error.to_string()),
        }
        while share.try_next_system_audio_block().is_some() {
            system_audio_blocks += 1;
        }
        submit_silence_if_due(
            &mut playback,
            &mut playback_phase,
            playback_format,
            channels,
            playback_period,
            &mut next_playback_submit,
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let microphone_blocks_after_removal = microphone_blocks - microphone_blocks_at_removal;
    let system_audio_blocks_after_removal = system_audio_blocks - system_audio_blocks_at_removal;
    let camera_frames_after_removal = camera_frames - camera_frames_at_removal;
    let screen_metrics_after_loss = share.screen().metrics();
    assert!(
        screen_error.is_some() || screen_metrics_after_loss.stream_failures > 0,
        "ScreenCaptureKit should report the removed display as a failed stream"
    );
    assert_eq!(
        screen_metrics_after_loss
            .frames_complete
            .saturating_sub(screen_metrics_at_removal.frames_complete),
        0,
        "the removed display must not keep producing complete frames"
    );
    assert!(
        camera_frames_after_removal > 0,
        "camera should remain live after screen loss"
    );
    assert!(
        microphone_blocks_after_removal > 0,
        "microphone should remain live after screen loss"
    );
    assert!(
        system_audio_blocks_after_removal > 0,
        "system tap should remain live until share stop"
    );
    share
        .stop()
        .expect("failed screen stream and process tap should clean up");

    eprintln!(
        "CONCURRENT_DISPLAY_HOTPLUG_REMOVED display_id={} frames_before_loss={} stream_failures={} screen_error={:?}; reconnect the same lowest-resolution external monitor now",
        target.display_id,
        screen_metrics_at_removal.frames_complete,
        screen_metrics_after_loss.stream_failures,
        screen_error
    );
    let reconnect_deadline = Instant::now() + DISPLAY_CHANGE_TIMEOUT;
    let reconnected_index = loop {
        camera_frames += drain_camera_frames(&mut camera_capture);
        microphone_blocks +=
            drain_microphone_blocks(&mut microphone, &mut last_microphone_sequence);
        submit_silence_if_due(
            &mut playback,
            &mut playback_phase,
            playback_format,
            channels,
            playback_period,
            &mut next_playback_submit,
        );
        let current = discover_screen_displays()
            .expect("screen display inventory should remain queryable during reconnect");
        if let Some(index) = current
            .iter()
            .position(|display| display.display_id == target.display_id)
        {
            break index;
        }
        assert!(
            Instant::now() < reconnect_deadline,
            "smaller display did not reconnect in time"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut recovered_share = screen_service
        .start_capture_with_system_audio(
            &adapters,
            "concurrent-display-hotplug-recovered",
            MacScreenCaptureRequest::Display(
                reconnected_index,
                MacScreenCaptureConfig::default().with_cursor_visible(true),
            ),
            MacAudioCaptureConfig::new(8, 4096).expect("bounded audio capture config"),
        )
        .unwrap_or_else(|error| panic!("screen/system-audio recovery failed: {error}"));
    let recovered_frame = wait_for_screen_frame(&mut recovered_share, Duration::from_secs(10));
    assert_eq!(
        recovered_frame.metadata().format.width,
        target.width_pixels as u32
    );
    assert_eq!(
        recovered_frame.metadata().format.height,
        target.height_pixels as u32
    );
    assert_eq!(
        recovered_frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    assert!(recovered_frame.cpu_bytes().is_none());
    drop(recovered_frame);

    let overlap_deadline = Instant::now() + Duration::from_secs(2);
    let mut recovered_screen_frames = 1_u64;
    let mut recovered_audio_blocks = 0_u64;
    let mut last_recovered_audio_sequence = 0_u64;
    while Instant::now() < overlap_deadline {
        camera_frames += drain_camera_frames(&mut camera_capture);
        microphone_blocks +=
            drain_microphone_blocks(&mut microphone, &mut last_microphone_sequence);
        while let Some(frame) = recovered_share
            .try_next_screen_frame()
            .expect("recovered screen stream should remain active")
        {
            recovered_screen_frames += 1;
            assert_eq!(
                frame.native_resource_kind(),
                Some(NativeResourceKind::GpuSurface)
            );
            assert!(frame.cpu_bytes().is_none());
        }
        while let Some(block) = recovered_share.try_next_system_audio_block() {
            assert!(block.metadata().sequence > last_recovered_audio_sequence);
            last_recovered_audio_sequence = block.metadata().sequence;
            recovered_audio_blocks += 1;
        }
        submit_silence_if_due(
            &mut playback,
            &mut playback_phase,
            playback_format,
            channels,
            playback_period,
            &mut next_playback_submit,
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(recovered_screen_frames > 1);
    assert!(recovered_audio_blocks > 0);
    assert!(camera_frames > camera_frames_at_removal);
    assert!(microphone_blocks > microphone_blocks_at_removal);
    recovered_share
        .stop()
        .expect("recovered screen/audio share should stop cleanly");
    recovered_share
        .stop()
        .expect("recovered combined stop should be idempotent");
    playback.stop().expect("playback should stop cleanly");
    microphone.stop().expect("microphone should stop cleanly");
    camera_capture.stop().expect("camera should stop cleanly");

    println!(
        "{{\"schema\":\"superiorteams.native-media-engine.concurrent-display-hotplug.v1\",\"result\":\"passed\",\"display_id\":{},\"resolution\":\"{}x{}\",\"camera_frames_during_loss\":{},\"microphone_blocks_during_loss\":{},\"system_audio_blocks_during_loss\":{},\"screen_stream_failures\":{},\"screen_error_observed\":{},\"recovered_screen_frames\":{},\"recovered_audio_blocks\":{},\"camera_stop\":\"clean\",\"microphone_stop\":\"clean\",\"playback_stop\":\"clean\",\"screen_stop\":\"clean\"}}",
        target.display_id,
        target.width_pixels,
        target.height_pixels,
        camera_frames_after_removal,
        microphone_blocks_after_removal,
        system_audio_blocks_after_removal,
        screen_metrics_after_loss.stream_failures,
        screen_error.is_some(),
        recovered_screen_frames,
        recovered_audio_blocks,
    );
}

fn configured_cycle_duration() -> Duration {
    let seconds = std::env::var(CYCLE_DURATION_ENV)
        .ok()
        .map(|value| {
            value.parse::<u64>().unwrap_or_else(|_| {
                panic!("{CYCLE_DURATION_ENV} must be an integer number of seconds")
            })
        })
        .unwrap_or(DEFAULT_CYCLE_DURATION.as_secs());
    assert!(
        (DEFAULT_CYCLE_DURATION.as_secs()..=MAX_CYCLE_DURATION_SECONDS).contains(&seconds),
        "{CYCLE_DURATION_ENV} must be between 60 and {MAX_CYCLE_DURATION_SECONDS} seconds"
    );
    Duration::from_secs(seconds)
}

fn submit_native_frame_on_metal(
    video_service: &VideoService<
        NativePlatformAdapters,
        NativePlatformAdapters,
        NativePlatformAdapters,
        NativePlatformAdapters,
    >,
    importer: &MacMetalFrameImporter,
    processor: &MacMetalVideoProcessor,
    frame: &VideoFrame,
    submissions: &mut VecDeque<(MacMetalVideoSubmission, (u32, u32))>,
    gpu_timings_ms: &mut Vec<f64>,
    gpu_backpressure_frames: &mut u64,
) {
    retire_completed_metal_submissions(submissions, gpu_timings_ms);
    let metadata = frame.metadata();
    assert_eq!(metadata.format.pixel_format, PixelFormat::Nv12);
    assert_eq!(
        frame.native_resource_kind(),
        Some(NativeResourceKind::GpuSurface)
    );
    assert!(frame.cpu_bytes().is_none());

    let conversion = MacMetalYuvConversion::resolve_colorimetry(metadata.format.colorimetry);
    let imported = video_service
        .import_native_frame(importer, frame)
        .expect("Core Video NV12 frame should import without CPU readback");
    assert_eq!(imported.planes().len(), 2);
    if submissions.len() >= 3 {
        *gpu_backpressure_frames += 1;
        return;
    }
    let expected_dimensions = (metadata.format.width, metadata.format.height);
    let submission = video_service
        .submit_processing(processor, (imported, conversion.conversion))
        .expect("Metal should accept the native NV12 frame");
    submissions.push_back((submission, expected_dimensions));
}

fn retire_completed_metal_submissions(
    submissions: &mut VecDeque<(MacMetalVideoSubmission, (u32, u32))>,
    gpu_timings_ms: &mut Vec<f64>,
) {
    while submissions
        .front()
        .is_some_and(|(submission, _)| submission.is_complete())
    {
        let (submission, expected_dimensions) = submissions
            .pop_front()
            .expect("front was checked as a completed submission");
        let (output, timing) = submission
            .wait_with_timing()
            .expect("Metal should complete the native NV12-to-BGRA compute");
        assert_eq!(
            (output.width(), output.height()),
            expected_dimensions,
            "Metal output must preserve the native frame dimensions"
        );
        gpu_timings_ms.push(
            timing
                .execution_seconds
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                .expect("completed Metal frame should expose a valid GPU execution time")
                * 1_000.0,
        );
    }
}

fn finish_metal_submissions(
    submissions: &mut VecDeque<(MacMetalVideoSubmission, (u32, u32))>,
    gpu_timings_ms: &mut Vec<f64>,
) {
    while let Some((submission, expected_dimensions)) = submissions.pop_front() {
        let (output, timing) = submission
            .wait_with_timing()
            .expect("Metal should drain all in-flight NV12 submissions during cleanup");
        assert_eq!(
            (output.width(), output.height()),
            expected_dimensions,
            "Metal output must preserve the native frame dimensions"
        );
        gpu_timings_ms.push(
            timing
                .execution_seconds
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                .expect("completed Metal frame should expose a valid GPU execution time")
                * 1_000.0,
        );
    }
}

fn timing_percentiles(samples: &[f64]) -> (f64, f64, f64) {
    assert!(
        !samples.is_empty(),
        "Metal timing needs at least one sample"
    );
    let mut sorted = samples.to_vec();
    assert!(
        sorted
            .iter()
            .all(|sample| sample.is_finite() && *sample >= 0.0),
        "Metal timing samples must be finite and non-negative"
    );
    sorted.sort_by(f64::total_cmp);
    let nearest_rank = |percentile: f64| {
        let index = ((sorted.len() as f64 * percentile).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        sorted[index]
    };
    (
        nearest_rank(0.50),
        nearest_rank(0.95),
        *sorted.last().expect("non-empty timing samples"),
    )
}

fn delivery_latency_ms(source_timestamp_ns: u64) -> f64 {
    // SAFETY: CoreAudio host-clock functions have no pointer preconditions.
    let now_ns = unsafe { AudioConvertHostTimeToNanos(AudioGetCurrentHostTime()) };
    now_ns.saturating_sub(source_timestamp_ns) as f64 / 1_000_000.0
}

fn distribution_percentiles(samples: &[f64]) -> (f64, f64, f64, f64) {
    assert!(!samples.is_empty(), "latency distribution needs samples");
    let mut sorted = samples.to_vec();
    assert!(
        sorted
            .iter()
            .all(|sample| sample.is_finite() && *sample >= 0.0),
        "latency samples must be finite and non-negative"
    );
    sorted.sort_by(f64::total_cmp);
    let nearest_rank = |percentile: f64| {
        let index = ((sorted.len() as f64 * percentile).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        sorted[index]
    };
    (
        nearest_rank(0.50),
        nearest_rank(0.95),
        nearest_rank(0.99),
        *sorted.last().expect("non-empty latency samples"),
    )
}

fn wait_for_screen_frame(
    share: &mut superiorteams_media_application::ManagedScreenAudioCapture<
        <NativePlatformAdapters as superiorteams_media_application::ports::screen_sharing::ScreenCapturePort>::Session,
        <NativePlatformAdapters as superiorteams_media_application::ports::audio::SystemAudioCapturePort>::Session,
    >,
    timeout: Duration,
) -> superiorteams_media_core::frame::VideoFrame {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(frame) = share
            .try_next_screen_frame()
            .expect("ScreenCaptureKit should deliver a screen frame")
        {
            return frame;
        }
        assert!(
            Instant::now() < deadline,
            "ScreenCaptureKit frame deadline expired"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn drain_camera_frames(capture: &mut MacCameraCapture) -> u64 {
    let mut frames = 0_u64;
    while let Some(frame) = capture.try_next_frame() {
        assert_eq!(
            frame.native_resource_kind(),
            Some(NativeResourceKind::GpuSurface)
        );
        assert!(frame.cpu_bytes().is_none());
        frames += 1;
    }
    frames
}

fn drain_microphone_blocks(capture: &mut MacAudioCapture, last_sequence: &mut u64) -> u64 {
    let mut blocks = 0_u64;
    while let Some(block) = capture.try_next_block() {
        assert!(block.metadata().sequence > *last_sequence);
        *last_sequence = block.metadata().sequence;
        blocks += 1;
    }
    blocks
}

fn submit_silence_if_due(
    playback: &mut superiorteams_media_application::ManagedMediaSession<
        superiorteams_media_platform::MacAudioPlayback,
    >,
    phase_frame: &mut u64,
    format: superiorteams_media_core::audio::AudioFormat,
    channels: usize,
    period: Duration,
    next_submit: &mut Instant,
) {
    let now = Instant::now();
    if now >= *next_submit {
        submit_tone_or_silence_block(playback, phase_frame, format, channels, false);
        *next_submit = now + period;
    }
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
        || {
            MacCameraCapture::start_with_unique_id_and_format(
                camera.unique_id.clone(),
                MacCameraFormatRequest {
                    width: 1920,
                    height: 1080,
                    media_subtype: u32::from_be_bytes(*b"420v"),
                    frame_rate_fps: Some(20),
                },
                8,
            )
        },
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
        || {
            MacAudioCapture::start_default(
                MacAudioCaptureConfig::new(MICROPHONE_CAPTURE_QUEUE_CAPACITY, 4096).unwrap(),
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
    assert!(!audio.is_empty(), "audio timestamps must be non-empty");
    assert!(!screen.is_empty(), "screen timestamps must be non-empty");
    assert!(audio.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(screen.windows(2).all(|pair| pair[0] <= pair[1]));

    // The streams are already timestamp-ordered. Advance one cursor through
    // the screen samples instead of comparing every audio block to every
    // screen frame (O(audio × screen)); this keeps long soak measurements
    // from spending substantial CPU in the test's reporting code.
    let mut screen_index = 0;
    let mut skews = Vec::with_capacity(audio.len());
    for audio_timestamp in audio {
        while screen_index + 1 < screen.len() && screen[screen_index + 1] <= *audio_timestamp {
            screen_index += 1;
        }
        let mut nearest = audio_timestamp.abs_diff(screen[screen_index]);
        if let Some(next_screen_timestamp) = screen.get(screen_index + 1) {
            nearest = nearest.min(audio_timestamp.abs_diff(*next_screen_timestamp));
        }
        skews.push(nearest as f64 / 1_000_000.0);
    }
    skews.sort_by(f64::total_cmp);
    let median = skews[skews.len() / 2];
    let p95_index = ((skews.len() - 1) * 95).div_ceil(100);
    (median, skews[p95_index])
}

#[test]
fn nearest_timestamp_skew_reports_nearest_pairs_and_percentiles() {
    let audio = [5_000_000, 15_000_000, 27_000_000, 55_000_000];
    let screen = [0, 20_000_000, 50_000_000];

    assert_eq!(nearest_timestamp_skew_ms(&audio, &screen), (5.0, 7.0));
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
