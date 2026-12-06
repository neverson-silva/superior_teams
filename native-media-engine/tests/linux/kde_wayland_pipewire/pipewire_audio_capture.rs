#![cfg(target_os = "linux")]

use std::{
    fs,
    time::{Duration, Instant},
};

use superiorteams_media_platform::{
    LinuxPipeWireAudioCapture, capture_pipewire_audio, capture_pipewire_system_audio,
    resolve_pipewire_audio_timestamp,
};

#[test]
fn uses_pipewire_pts_and_falls_back_for_missing_or_negative_timestamps() {
    assert_eq!(
        resolve_pipewire_audio_timestamp(Some(42_000), 99),
        (42_000, false)
    );
    assert_eq!(resolve_pipewire_audio_timestamp(None, 99), (99, true));
    assert_eq!(resolve_pipewire_audio_timestamp(Some(-1), 99), (99, true));
}

#[test]
fn rejects_zero_duration_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_audio(Duration::ZERO, "61").unwrap_err(),
        "audio capture duration must be greater than zero"
    );
}

#[test]
fn rejects_an_empty_target_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_audio(Duration::from_secs(1), " \t").unwrap_err(),
        "PipeWire audio target must be a node id or node name"
    );
}

#[test]
fn rejects_invalid_system_audio_requests_before_connecting_to_pipewire() {
    assert_eq!(
        capture_pipewire_system_audio(Duration::ZERO, "62").unwrap_err(),
        "audio capture duration must be greater than zero"
    );
    assert_eq!(
        capture_pipewire_system_audio(Duration::from_secs(1), "  ").unwrap_err(),
        "PipeWire audio target must be a node id or node name"
    );
}

#[test]
#[ignore = "captures microphone data through PipeWire; set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name"]
fn selected_pipewire_microphone_stream_delivers_real_audio_blocks() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name");
    let metrics = capture_pipewire_audio(Duration::from_secs(2), &target)
        .expect("PipeWire should deliver microphone blocks");
    println!("PipeWire microphone capture metrics: {metrics:?}");

    assert_ne!(metrics.stream_node_id, u32::MAX);
    assert!(metrics.sample_rate_hz > 0);
    assert!(metrics.channels > 0);
    assert!(metrics.blocks_received > 0);
    assert!(metrics.frames_per_channel > 0);
    assert_eq!(metrics.queue_overflows, 0);
    assert_eq!(metrics.buffer_pool_starvations, 0);
    assert!(metrics.native_buffers_held > 0);
    assert_eq!(metrics.native_buffers_held, metrics.native_buffers_released);
    assert_eq!(metrics.release_queue_overflows, 0);
}

#[test]
#[ignore = "opens a persistent microphone stream through PipeWire; set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name"]
fn persistent_pipewire_session_delivers_and_recycles_audio_blocks() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name");
    let mut capture = LinuxPipeWireAudioCapture::start(&target)
        .expect("PipeWire should start a microphone capture session");
    assert_ne!(capture.metrics().stream_node_id, u32::MAX);
    let mut blocks_received = 0;
    while blocks_received < 32 {
        let block = capture
            .next_block(Duration::from_secs(2))
            .expect("PipeWire session should remain active")
            .expect("PipeWire session should deliver audio blocks");
        assert!(!block.samples().is_empty());
        assert!(block.metadata().frames_per_channel > 0);
        blocks_received += 1;
        drop(block);
    }
    let retained_block = capture
        .next_block(Duration::from_secs(2))
        .expect("PipeWire session should remain active")
        .expect("PipeWire session should deliver a block to retain across stop");
    let pending_stop = capture
        .stop()
        .expect_err("stop must wait instead of invalidating an externally retained buffer");
    assert!(pending_stop.contains("retained native buffer"));
    assert!(!retained_block.samples().is_empty());
    drop(retained_block);
    capture
        .stop()
        .expect("PipeWire should stop after the retained block is released");
    capture
        .stop()
        .expect("stopping PipeWire twice should be safe");
    while let Some(block) = capture.try_next_block() {
        drop(block);
    }
    assert!(
        capture
            .next_block(Duration::from_secs(1))
            .expect("stopped PipeWire sessions should stay closed")
            .is_none()
    );
    let metrics = capture.metrics();
    assert!(metrics.blocks_received >= 32);
    assert_eq!(metrics.queue_overflows, 0);
    assert_eq!(metrics.buffer_pool_starvations, 0);
    assert!(metrics.native_buffers_held >= 32);
    assert_eq!(metrics.native_buffers_held, metrics.native_buffers_released);
    assert_eq!(metrics.release_queue_overflows, 0);
}

#[derive(Clone, Copy, Debug)]
struct ProcessFootprint {
    resident_kib: u64,
    threads: usize,
    descriptors: usize,
}

fn process_footprint() -> ProcessFootprint {
    let status = fs::read_to_string("/proc/self/status")
        .expect("Linux process status should be readable during the soak");
    let resident_kib = status
        .lines()
        .find_map(|line| {
            let value = line.strip_prefix("VmRSS:")?;
            value.split_whitespace().next()?.parse().ok()
        })
        .expect("Linux process status should report VmRSS");
    let threads = status
        .lines()
        .find_map(|line| {
            let value = line.strip_prefix("Threads:")?;
            value.trim().parse().ok()
        })
        .expect("Linux process status should report Threads");
    let descriptors = fs::read_dir("/proc/self/fd")
        .expect("Linux process descriptor table should be readable")
        .count();

    ProcessFootprint {
        resident_kib,
        threads,
        descriptors,
    }
}

#[test]
#[ignore = "15-minute PipeWire microphone soak; set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET and optionally SUPERIORTEAMS_PIPEWIRE_AUDIO_SOAK_SECONDS"]
fn pipewire_microphone_soak_has_no_queue_overruns_or_leaked_native_buffers() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET")
        .expect("set SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET to an Audio/Source id or name");
    let soak_seconds = std::env::var("SUPERIORTEAMS_PIPEWIRE_AUDIO_SOAK_SECONDS")
        .map(|value| {
            value
                .parse::<u64>()
                .expect("SUPERIORTEAMS_PIPEWIRE_AUDIO_SOAK_SECONDS must be an integer")
        })
        .unwrap_or(15 * 60);
    assert!(
        soak_seconds > 0,
        "audio soak duration must be greater than zero"
    );

    let before = process_footprint();
    let mut capture = LinuxPipeWireAudioCapture::start(&target)
        .expect("PipeWire should start a microphone capture session");
    let deadline = Instant::now() + Duration::from_secs(soak_seconds);
    let mut next_report = Instant::now() + Duration::from_secs(soak_seconds.min(300));
    let mut blocks_consumed = 0_u64;
    let mut frames_consumed = 0_u64;
    let mut footprint_samples = vec![before];

    eprintln!(
        "PIPEWIRE_AUDIO_SOAK_STARTED target={target:?} seconds={soak_seconds} footprint={before:?}"
    );
    while Instant::now() < deadline {
        match capture.next_block(Duration::from_secs(1)) {
            Ok(Some(block)) => {
                assert!(!block.samples().is_empty());
                frames_consumed += u64::try_from(block.metadata().frames_per_channel)
                    .expect("frame count should fit the aggregate metric");
                blocks_consumed += 1;
                drop(block);
            }
            Ok(None) => {}
            Err(error) => panic!(
                "PipeWire microphone capture failed during soak: {error}; metrics={:?}",
                capture.metrics()
            ),
        }

        if Instant::now() >= next_report {
            let footprint = process_footprint();
            footprint_samples.push(footprint);
            eprintln!(
                "PIPEWIRE_AUDIO_SOAK_SAMPLE elapsed_seconds={} blocks={blocks_consumed} frames={frames_consumed} metrics={:?} footprint={footprint:?}",
                soak_seconds - deadline.saturating_duration_since(Instant::now()).as_secs(),
                capture.metrics()
            );
            next_report += Duration::from_secs(soak_seconds.min(300));
        }
    }

    capture
        .stop()
        .expect("PipeWire microphone stream should stop cleanly after the soak");
    while let Some(block) = capture.try_next_block() {
        drop(block);
    }
    let metrics = capture.metrics();
    let after = process_footprint();
    footprint_samples.push(after);
    let resident_delta_kib = i128::from(after.resident_kib) - i128::from(before.resident_kib);

    eprintln!(
        "PIPEWIRE_AUDIO_SOAK_FINISHED blocks={blocks_consumed} frames={frames_consumed} rss_delta_kib={resident_delta_kib} metrics={metrics:?} footprint_samples={footprint_samples:?}"
    );
    assert!(blocks_consumed > 0, "metrics={metrics:?}");
    assert!(frames_consumed > 0, "metrics={metrics:?}");
    assert_eq!(metrics.queue_overflows, 0, "metrics={metrics:?}");
    assert_eq!(metrics.buffer_pool_starvations, 0, "metrics={metrics:?}");
    assert_eq!(metrics.release_queue_overflows, 0, "metrics={metrics:?}");
    assert_eq!(metrics.malformed_buffers, 0, "metrics={metrics:?}");
    assert!(metrics.native_buffers_held > 0, "metrics={metrics:?}");
    assert_eq!(
        metrics.native_buffers_held, metrics.native_buffers_released,
        "metrics={metrics:?}"
    );
    assert_eq!(
        before.threads, after.threads,
        "PipeWire worker threads should return to baseline after stop"
    );
    assert_eq!(
        before.descriptors, after.descriptors,
        "PipeWire file descriptors should return to baseline after stop"
    );
    assert!(
        footprint_samples.len() >= 2,
        "footprint_samples={footprint_samples:?}"
    );
}

#[test]
#[ignore = "captures PipeWire sink monitor audio; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name and play audio during capture"]
fn selected_pipewire_sink_monitor_delivers_system_audio_blocks() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let metrics = capture_pipewire_system_audio(Duration::from_secs(4), &target)
        .expect("PipeWire should deliver sink monitor blocks");

    assert!(metrics.captures_sink_monitor);
    assert_ne!(metrics.stream_node_id, u32::MAX);
    assert!(metrics.sample_rate_hz > 0);
    assert!(metrics.channels > 0);
    assert!(metrics.blocks_received > 0);
    assert!(metrics.frames_per_channel > 0);
    assert!(metrics.peak() > 0.0, "monitor received only silent samples");
    assert_eq!(metrics.queue_overflows, 0);
    assert_eq!(metrics.buffer_pool_starvations, 0);
    assert!(metrics.native_buffers_held > 0);
    assert_eq!(metrics.native_buffers_held, metrics.native_buffers_released);
    assert_eq!(metrics.release_queue_overflows, 0);
}

#[test]
#[ignore = "15-minute passive PipeWire sink-monitor soak; set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK and optionally SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SOAK_SECONDS"]
fn pipewire_sink_monitor_soak_releases_buffers_and_cleans_up_resources() {
    let target = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let soak_seconds = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SOAK_SECONDS")
        .map(|value| {
            value
                .parse::<u64>()
                .expect("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SOAK_SECONDS must be an integer")
        })
        .unwrap_or(15 * 60);
    assert!(
        soak_seconds > 0,
        "audio soak duration must be greater than zero"
    );

    let before = process_footprint();
    let mut capture = LinuxPipeWireAudioCapture::start_sink_monitor(&target)
        .expect("PipeWire should start the selected sink monitor");
    assert!(capture.metrics().captures_sink_monitor);
    let deadline = Instant::now() + Duration::from_secs(soak_seconds);
    let mut next_report = Instant::now() + Duration::from_secs(soak_seconds.min(300));
    let mut blocks_consumed = 0_u64;
    let mut frames_consumed = 0_u64;
    let mut footprint_samples = vec![before];

    eprintln!(
        "PIPEWIRE_SINK_SOAK_STARTED target={target:?} seconds={soak_seconds} footprint={before:?}"
    );
    while Instant::now() < deadline {
        match capture.next_block(Duration::from_secs(1)) {
            Ok(Some(block)) => {
                assert!(!block.samples().is_empty());
                frames_consumed += u64::try_from(block.metadata().frames_per_channel)
                    .expect("frame count should fit the aggregate metric");
                blocks_consumed += 1;
                drop(block);
            }
            Ok(None) => {}
            Err(error) => panic!(
                "PipeWire sink monitor failed during soak: {error}; metrics={:?}",
                capture.metrics()
            ),
        }

        if Instant::now() >= next_report {
            let footprint = process_footprint();
            footprint_samples.push(footprint);
            eprintln!(
                "PIPEWIRE_SINK_SOAK_SAMPLE elapsed_seconds={} blocks={blocks_consumed} frames={frames_consumed} metrics={:?} footprint={footprint:?}",
                soak_seconds - deadline.saturating_duration_since(Instant::now()).as_secs(),
                capture.metrics()
            );
            next_report += Duration::from_secs(soak_seconds.min(300));
        }
    }

    capture
        .stop()
        .expect("PipeWire sink-monitor stream should stop cleanly after the soak");
    while let Some(block) = capture.try_next_block() {
        drop(block);
    }
    let metrics = capture.metrics();
    let after = process_footprint();
    footprint_samples.push(after);
    let resident_delta_kib = i128::from(after.resident_kib) - i128::from(before.resident_kib);

    eprintln!(
        "PIPEWIRE_SINK_SOAK_FINISHED blocks={blocks_consumed} frames={frames_consumed} rss_delta_kib={resident_delta_kib} metrics={metrics:?} footprint_samples={footprint_samples:?}"
    );
    assert!(metrics.captures_sink_monitor, "metrics={metrics:?}");
    assert!(blocks_consumed > 0, "metrics={metrics:?}");
    assert!(frames_consumed > 0, "metrics={metrics:?}");
    assert_eq!(metrics.queue_overflows, 0, "metrics={metrics:?}");
    assert_eq!(metrics.buffer_pool_starvations, 0, "metrics={metrics:?}");
    assert_eq!(metrics.release_queue_overflows, 0, "metrics={metrics:?}");
    assert_eq!(metrics.malformed_buffers, 0, "metrics={metrics:?}");
    assert!(metrics.native_buffers_held > 0, "metrics={metrics:?}");
    assert_eq!(
        metrics.native_buffers_held, metrics.native_buffers_released,
        "metrics={metrics:?}"
    );
    assert_eq!(
        before.threads, after.threads,
        "PipeWire worker threads should return to baseline after stop"
    );
    assert_eq!(
        before.descriptors, after.descriptors,
        "PipeWire file descriptors should return to baseline after stop"
    );
    assert!(
        footprint_samples.len() >= 2,
        "footprint_samples={footprint_samples:?}"
    );
}
