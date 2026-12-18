#![cfg(target_os = "linux")]

use std::{
    collections::VecDeque,
    fs,
    time::{Duration, Instant},
};

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_core::codec::{
    HardwareAccelerationPolicy, VideoCodec, VideoCodecProfile, VideoEncoderConfig,
};
use superiorteams_media_core::frame::NativeResourceKind;
use superiorteams_media_core::frame::PixelFormat;
use superiorteams_media_engine::{
    CameraAccess, LinuxCameraPermissionOutcome, LinuxPipeWireAudioCaptureRequest,
    LinuxPortalCameraCaptureRequest, LinuxPortalScreenCaptureRequest, LinuxPortalSourceSelection,
    LinuxVideoCodecBackend, LinuxVideoDecoderRequest, LinuxVideoEncoderRequest,
    LinuxVulkanVideoProcessRequest, MediaEngine, MicrophoneAccess, NativePlatformAdapters,
};
use superiorteams_media_platform::linux_model::{
    LinuxRuntimeSnapshot, PortalCaptureFailureStage, PortalCaptureOutcome, Probe, build_report,
};
use superiorteams_media_platform::{
    LinuxPortalNativeVideoFrame, LinuxVulkanDmaBufImage, capture_portal_screencast,
};

#[test]
fn linux_microphone_permission_result_does_not_claim_pre_authorization() {
    let engine = MediaEngine::for_host();
    let decision = engine
        .permissions()
        .request_permission(MicrophoneAccess)
        .expect("PipeWire microphone policy can be queried without opening a stream");
    assert_eq!(
        decision,
        superiorteams_media_engine::LinuxMicrophonePermissionDecision::EnforcedWhenPipeWireStreamStarts
    );
}

#[test]
#[ignore = "opens the KDE Camera portal consent dialog; allow camera access to exercise the granted PipeWire remote"]
fn camera_portal_permission_captures_through_its_scoped_pipewire_remote() {
    let engine = MediaEngine::for_host();
    let receiver = engine
        .permissions()
        .request_permission(CameraAccess)
        .expect("camera permission worker should start");
    let outcome = receiver
        .recv_timeout(Duration::from_secs(125))
        .expect("Camera portal should return a decision within its timeout");
    let grant = match outcome {
        LinuxCameraPermissionOutcome::Granted(grant) => grant,
        LinuxCameraPermissionOutcome::Denied(reason) => {
            panic!("camera portal denied permission: {reason}");
        }
        LinuxCameraPermissionOutcome::Cancelled(reason) => {
            panic!("camera portal permission was cancelled: {reason}");
        }
        LinuxCameraPermissionOutcome::Restricted(reason) => {
            panic!("camera portal access is restricted: {reason}");
        }
        LinuxCameraPermissionOutcome::Failed(reason) => {
            panic!("camera portal request failed: {reason}");
        }
    };
    let target_object = std::env::var("SUPERIORTEAMS_CAMERA_PIPEWIRE_TARGET")
        .unwrap_or_else(|_| "v4l2_input.pci-0000_00_14.0-usb-0_6_1.0".to_owned());
    let result = engine
        .video()
        .capture_source(LinuxPortalCameraCaptureRequest {
            duration: Duration::from_secs(3),
            target_object,
            access: grant,
        })
        .expect("camera frames should be captured through the granted Camera portal remote");
    assert!(result.metrics.frames_received > 0);
    assert!(!result.frames.is_empty());
}

#[test]
fn dbus_unavailable_and_unsupported_screencast_interface_fail_closed() {
    let dbus_unavailable = LinuxRuntimeSnapshot {
        portal_service: Probe::Failed("session D-Bus unavailable".into()),
        portal_screencast_interface: Probe::Failed("session D-Bus unavailable".into()),
        ..Default::default()
    };
    let portal = build_report(&dbus_unavailable, "aarch64")
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "xdg-desktop-portal/pipewire")
        .unwrap()
        .clone();
    assert_eq!(portal.evidence, EvidenceLevel::Failed);
    assert_eq!(portal.reason.as_deref(), Some("session D-Bus unavailable"));

    let unsupported = LinuxRuntimeSnapshot {
        portal_service: Probe::Connected(()),
        portal_screencast_interface: Probe::Connected(0),
        ..Default::default()
    };
    let portal = build_report(&unsupported, "aarch64")
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "xdg-desktop-portal/pipewire")
        .unwrap()
        .clone();
    assert_eq!(portal.evidence, EvidenceLevel::Failed);
    assert_eq!(
        portal.reason.as_deref(),
        Some("ScreenCast interface reported unsupported version 0")
    );
}

#[test]
fn portal_timeout_is_reported_as_a_failed_stage_with_its_cause() {
    let timeout = LinuxRuntimeSnapshot {
        portal_service: Probe::Connected(()),
        portal_screencast_interface: Probe::Connected(6),
        portal_capture: PortalCaptureOutcome::Failed {
            stage: PortalCaptureFailureStage::Timeout,
            reason: "timed out waiting for the system ScreenCast picker".into(),
        },
        ..Default::default()
    };
    let portal = build_report(&timeout, "aarch64")
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "xdg-desktop-portal/pipewire")
        .unwrap()
        .clone();
    assert_eq!(portal.evidence, EvidenceLevel::Failed);
    assert_eq!(
        portal.reason.as_deref(),
        Some("Portal Timeout failed: timed out waiting for the system ScreenCast picker")
    );
    assert_eq!(portal.facts["capture_outcome"], "failed");
}

#[test]
fn every_portal_transport_and_stream_failure_stage_fails_closed() {
    for stage in [
        PortalCaptureFailureStage::CreateSession,
        PortalCaptureFailureStage::SelectSources,
        PortalCaptureFailureStage::Start,
        PortalCaptureFailureStage::OpenPipeWireRemote,
        PortalCaptureFailureStage::ConnectPipeWire,
        PortalCaptureFailureStage::CreateStream,
        PortalCaptureFailureStage::ReceiveFrame,
        PortalCaptureFailureStage::Timeout,
    ] {
        let snapshot = LinuxRuntimeSnapshot {
            portal_service: Probe::Connected(()),
            portal_screencast_interface: Probe::Connected(6),
            portal_capture: PortalCaptureOutcome::Failed {
                stage,
                reason: "native failure detail".into(),
            },
            ..Default::default()
        };
        let report = build_report(&snapshot, "aarch64");
        let portal = report
            .records_for(ResourceKind::ScreenCapture)
            .find(|record| record.backend == "xdg-desktop-portal/pipewire")
            .unwrap();
        assert_eq!(portal.evidence, EvidenceLevel::Failed, "stage {stage:?}");
        assert_eq!(
            portal.reason.as_deref(),
            Some(format!("Portal {stage:?} failed: native failure detail").as_str()),
            "stage {stage:?}"
        );
        let route = report
            .records_for(ResourceKind::ScreenCapture)
            .find(|record| record.backend == "linux-capture-route")
            .unwrap();
        assert_eq!(route.facts["selected_backend"], "none", "stage {stage:?}");
    }
}

#[test]
#[ignore = "opens the system ScreenCast picker and requires a Wayland/XDG Portal + PipeWire session"]
fn portal_picker_connects_pipewire_and_delivers_real_screen_frames() {
    let result = capture_portal_screencast(Duration::from_secs(3))
        .expect("select a screen/window in the system picker and allow capture");
    let metrics = result.metrics;
    println!(
        "Portal SPA buffers: format={} MemPtr={} MemFd={} DMA_BUF={} CPU-mapped={} frames/{} bytes",
        metrics.video_format_raw,
        metrics.buffer_data.mem_ptr,
        metrics.buffer_data.mem_fd,
        metrics.buffer_data.dma_buf,
        metrics.cpu_mapped_frames,
        metrics.cpu_mapped_bytes,
    );

    assert_ne!(metrics.pipewire_node_id, 0);
    assert!(metrics.frames_received > 0);
    assert!(metrics.payload_bytes_received > 0);
    assert!(metrics.width > 0);
    assert!(metrics.height > 0);
    assert_eq!(metrics.cpu_frames_copied, 0);
    assert_eq!(metrics.cpu_copy_bytes, 0);
    assert!(metrics.cpu_mapped_frames > 0 || metrics.buffer_data.dma_buf > 0);
    assert!(metrics.cpu_mapped_bytes > 0 || metrics.buffer_data.dma_buf > 0);
    assert!(metrics.native_buffers_held > 0);
    assert_eq!(
        result.frames.len() as u64 + metrics.queue_dropped_oldest,
        metrics.native_buffers_held
    );
    let mut dma_buf_descriptor_seen = false;
    for frame in result.frames {
        assert_eq!(frame.metadata().format.width, metrics.width);
        assert_eq!(frame.metadata().format.height, metrics.height);
        assert_eq!(frame.cpu_bytes(), None);
        assert_eq!(
            frame.native_resource_kind(),
            Some(NativeResourceKind::Opaque)
        );
        let resource = frame
            .native_resource()
            .and_then(|resource| {
                resource
                    .as_any()
                    .downcast_ref::<LinuxPortalNativeVideoFrame>()
            })
            .expect("screen frame should retain the Portal PipeWire buffer");
        let plane_count = frame.metadata().format.planes.len();
        assert_eq!(resource.plane_count(), plane_count);
        let descriptors: Vec<_> = (0..plane_count)
            .filter_map(|index| resource.dma_buf_plane(index))
            .collect();
        for index in 0..plane_count {
            let cpu_plane = resource.plane_bytes(index);
            if let Some(cpu_plane) = cpu_plane {
                assert!(!cpu_plane.is_empty());
            } else {
                assert!(
                    resource.dma_buf_plane(index).is_some(),
                    "an unmapped plane must expose a retained DMA-BUF descriptor"
                );
            }
            assert!(
                resource
                    .plane_row_stride(index)
                    .is_some_and(|stride| stride > 0)
            );
        }
        if !descriptors.is_empty() {
            dma_buf_descriptor_seen = true;
            assert_eq!(descriptors.len(), plane_count);
            for descriptor in &descriptors {
                assert!(descriptor.fd() >= 0);
                assert!(descriptor.size() > 0);
                assert!(descriptor.row_stride() > 0);
            }
            if let Ok(image) = LinuxVulkanDmaBufImage::import_planes(
                &frame,
                &descriptors,
                metrics.width,
                metrics.height,
            ) {
                assert_ne!(image.image_handle(), 0);
                assert_ne!(image.device_handle(), 0);
                assert_ne!(image.queue_handle(), 0);
            }
        }
    }
    if metrics.buffer_data.dma_buf > 0 {
        assert!(
            dma_buf_descriptor_seen,
            "DMA-BUF frames retain import metadata"
        );
    }
}

#[test]
#[ignore = "opens the system ScreenCast picker; cancel it to verify the live cancellation path"]
fn live_portal_picker_cancellation_is_reported_without_starting_capture() {
    let engine = MediaEngine::for_host();
    let result = engine.screen_sharing().start_capture(
        "linux-portal-cancellation-test",
        LinuxPortalScreenCaptureRequest {
            selection: LinuxPortalSourceSelection::MonitorOrWindow,
        },
    );
    let Err(error) = result else {
        panic!("Portal cancellation test must not select a source or start capture");
    };
    assert!(
        error.to_string().to_ascii_lowercase().contains("cancel"),
        "Portal should report cancellation distinctly: {error}"
    );
}

#[test]
#[ignore = "opens the system ScreenCast picker and exercises a live managed Portal session"]
fn portal_managed_session_delivers_frames_until_stopped() {
    use std::{thread, time::Instant};

    let engine = MediaEngine::for_host();
    let mut capture = engine
        .screen_sharing()
        .start_capture(
            "linux-portal-session-test",
            LinuxPortalScreenCaptureRequest {
                selection: LinuxPortalSourceSelection::MonitorOrWindow,
            },
        )
        .expect("select a screen/window in the system picker and allow capture");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut frames = 0_u64;
    while Instant::now() < deadline {
        match capture
            .try_next_screen_frame()
            .expect("Portal session remains connected")
        {
            Some(_) => frames += 1,
            None => thread::sleep(Duration::from_millis(2)),
        }
    }
    let metrics = capture.metrics();
    capture.stop().expect("Portal session stops cleanly");
    assert!(
        frames > 4,
        "Portal PipeWire buffers should be returned and reused throughout the managed session: {frames} frames"
    );
    assert!(metrics.frames_received >= frames);
    assert!(metrics.native_buffers_released > 0, "{metrics:?}");
    assert_ne!(capture.screen_source().pipewire_node_id, 0);
}

#[test]
#[ignore = "opens the system ScreenCast picker and validates live PipeWire pause/resume"]
fn portal_managed_session_pauses_without_ending_portal_consent_and_resumes_frames() {
    use std::{thread, time::Instant};

    let engine = MediaEngine::for_host();
    let mut capture = engine
        .screen_sharing()
        .start_capture(
            "linux-portal-pause-resume-test",
            LinuxPortalScreenCaptureRequest {
                selection: LinuxPortalSourceSelection::MonitorOrWindow,
            },
        )
        .expect("select a screen/window in the system picker and allow capture");
    let first_frame_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < first_frame_deadline
        && capture
            .try_next_screen_frame()
            .expect("Portal session remains connected")
            .is_none()
    {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(capture.metrics().frames_received > 0);

    capture
        .pause()
        .expect("PipeWire screen stream should pause");
    assert!(capture.metrics().stream_paused);
    let paused_frames = capture.metrics().frames_received;
    thread::sleep(Duration::from_millis(500));
    assert_eq!(capture.metrics().frames_received, paused_frames);
    assert!(
        capture
            .try_next_screen_frame()
            .expect("paused Portal session stays available")
            .is_none()
    );

    capture
        .resume()
        .expect("PipeWire screen stream should resume");
    assert!(!capture.metrics().stream_paused);
    let resumed_frame_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < resumed_frame_deadline
        && capture.metrics().frames_received <= paused_frames
    {
        let _ = capture
            .try_next_screen_frame()
            .expect("resumed Portal session remains connected");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(capture.metrics().frames_received > paused_frames);
    capture
        .stop()
        .expect("Portal session stops cleanly after resume");
}

#[test]
#[ignore = "select a window in the system picker, then stop sharing from the compositor control"]
fn portal_session_revocation_stops_the_active_capture_without_reopening_picker() {
    use std::{thread, time::Instant};

    let engine = MediaEngine::for_host();
    let mut capture = engine
        .screen_sharing()
        .start_capture(
            "linux-portal-session-revocation-test",
            LinuxPortalScreenCaptureRequest {
                selection: LinuxPortalSourceSelection::Window,
            },
        )
        .expect("select an application window in the system ScreenCast picker");

    let first_frame_deadline = Instant::now() + Duration::from_secs(15);
    let mut received_frames = 0_u64;
    while Instant::now() < first_frame_deadline && received_frames == 0 {
        match capture
            .try_next_screen_frame()
            .expect("Portal session should remain active until the user stops sharing")
        {
            Some(_) => received_frames += 1,
            None => thread::sleep(Duration::from_millis(5)),
        }
    }
    assert!(
        received_frames > 0,
        "Portal should deliver a frame before revocation"
    );
    println!(
        "PORTAL_SESSION_ACTIVE frames={received_frames}; stop sharing from the compositor now"
    );

    let close_deadline = Instant::now() + Duration::from_secs(90);
    let mut terminal_error = None;
    while Instant::now() < close_deadline {
        match capture.try_next_screen_frame() {
            Ok(Some(_)) => received_frames += 1,
            Ok(None) => thread::sleep(Duration::from_millis(5)),
            Err(error) => {
                terminal_error = Some(error.to_string());
                break;
            }
        }
    }
    let terminal_error = terminal_error.expect(
        "Portal revocation should close the session and stop capture without requesting new consent",
    );
    assert!(
        terminal_error.to_ascii_lowercase().contains("closed"),
        "Portal revocation should produce a session-closed error: {terminal_error}"
    );
    let cleanup_error = capture.stop().err().map(|error| error.to_string());
    assert!(
        cleanup_error
            .as_deref()
            .is_none_or(|error| error.to_ascii_lowercase().contains("closed")),
        "closing a revoked session should clean up without a new failure: {cleanup_error:?}"
    );
    println!(
        "PORTAL_SESSION_REVOKED frames={received_frames} terminal_error={terminal_error:?} cleanup_error={cleanup_error:?}"
    );
}

#[test]
#[ignore = "opens the system ScreenCast picker; select an application window for Portal→Vulkan→H.264→decode"]
fn portal_window_frames_complete_vulkan_h264_roundtrip() {
    use std::{thread, time::Instant};

    let engine = MediaEngine::for_host();
    let processor = engine
        .video()
        .open_processor()
        .expect("hardware Vulkan processor should initialize before Portal capture");
    let mut capture = engine
        .screen_sharing()
        .start_capture(
            "linux-portal-vulkan-h264-roundtrip",
            LinuxPortalScreenCaptureRequest {
                selection: LinuxPortalSourceSelection::Window,
            },
        )
        .expect("select the Firefox window in the KDE ScreenCast picker");

    let mut encoder = None;
    let mut captured_format = None;
    let mut vulkan_frames = 0_u64;
    let mut vulkan_host_pointer_source_bytes = 0_u64;
    let mut vulkan_upload_bytes = 0_u64;
    let mut vulkan_readback_bytes = 0_u64;
    let mut vulkan_host_pointer_cache_hits = 0_u64;
    let mut vulkan_host_pointer_fallback_reason = None;
    let mut source_frames_submitted = 0_u64;
    let deadline = Instant::now() + Duration::from_secs(90);
    while source_frames_submitted < 30 && Instant::now() < deadline {
        let Some(source) = capture
            .try_next_screen_frame()
            .expect("Portal stream should remain active")
        else {
            thread::sleep(Duration::from_millis(2));
            continue;
        };
        let metadata = source.metadata();
        let source_pixel_format = metadata.format.pixel_format;
        let (frame, processor_submission) = match source_pixel_format {
            PixelFormat::Bgra8 | PixelFormat::Yuyv => {
                let submission = engine
                    .video()
                    .submit_processing(&processor, LinuxVulkanVideoProcessRequest { frame: source })
                    .expect("Portal CPU-mapped screen frame should process through Vulkan");
                (submission.frame.clone(), Some(submission))
            }
            PixelFormat::Nv12 => (source, None),
            unsupported => {
                panic!("Portal screen encoder path does not support {unsupported:?} frames")
            }
        };
        let frame_metadata = frame.metadata();
        let format_key = (
            source_pixel_format,
            frame_metadata.format.width,
            frame_metadata.format.height,
        );
        if let Some(expected) = captured_format {
            assert_eq!(
                format_key, expected,
                "Portal changed its negotiated format mid-session"
            );
        } else {
            captured_format = Some(format_key);
        }

        if let Some(submission) = processor_submission {
            vulkan_frames += submission.metrics.frames_processed;
            vulkan_host_pointer_source_bytes += submission.metrics.host_pointer_source_bytes_read;
            vulkan_upload_bytes += submission.metrics.upload_bytes;
            vulkan_readback_bytes += submission.metrics.readback_bytes;
            vulkan_host_pointer_cache_hits += if submission.metrics.host_pointer_import_cache_hit {
                1
            } else {
                0
            };
            if vulkan_host_pointer_fallback_reason.is_none() {
                vulkan_host_pointer_fallback_reason = submission
                    .metrics
                    .host_pointer_import_fallback_reason
                    .clone();
            }
        }
        if encoder.is_none() {
            let config = VideoEncoderConfig::new(
                VideoCodec::H264,
                VideoCodecProfile::H264Baseline,
                frame_metadata.format.width,
                frame_metadata.format.height,
                30,
                1,
                2_500_000,
                30,
                HardwareAccelerationPolicy::PreferHardware,
            )
            .expect("Portal dimensions should form a valid H.264 configuration");
            encoder = Some(
                engine
                    .video()
                    .open_encoder(LinuxVideoEncoderRequest {
                        config,
                        packet_queue_capacity: 64,
                        max_packet_bytes: 4 * 1024 * 1024,
                    })
                    .expect("H.264 hardware encoder or explicit software fallback should open"),
            );
        }
        engine
            .video()
            .submit_encoder_frame(encoder.as_mut().unwrap(), &frame)
            .expect("Portal or Vulkan frame should be accepted by the H.264 encoder");
        source_frames_submitted += 1;
    }
    capture.stop().expect("Portal capture should stop cleanly");
    assert_eq!(
        source_frames_submitted, 30,
        "Portal did not deliver 30 frames in time"
    );

    let mut encoder = encoder.expect("at least one Portal frame should initialize H.264");
    engine.video().finish_encoder(&mut encoder).unwrap();
    let packets: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_encoded_packet(&encoder)).collect();
    let encoder_metrics = encoder.metrics();
    assert!(!packets.is_empty(), "H.264 encoder produced no packets");
    assert_eq!(encoder_metrics.frames_submitted, source_frames_submitted);
    assert_eq!(encoder_metrics.frames_output, packets.len() as u64);
    assert_eq!(encoder_metrics.frames_dropped, 0);
    let stream_config = encoder
        .stream_config()
        .expect("H.264 encoder should publish stream configuration");
    let encoder_backend = encoder.backend();
    if encoder_backend == LinuxVideoCodecBackend::OpenH264Software {
        assert_eq!(
            encoder_metrics.frames_output + encoder_metrics.frames_skipped,
            source_frames_submitted,
            "every submitted frame must produce a packet or count as a rate-control skip"
        );
    }
    let mut decoder = engine
        .video()
        .open_decoder(LinuxVideoDecoderRequest {
            stream_config,
            acceleration: HardwareAccelerationPolicy::PreferHardware,
            frame_queue_capacity: 64,
        })
        .expect("H.264 hardware decoder or explicit software fallback should open");
    for packet in &packets {
        engine
            .video()
            .submit_decoder_packet(&mut decoder, packet)
            .unwrap();
    }
    engine.video().finish_decoder(&mut decoder).unwrap();
    let decoded: Vec<_> =
        std::iter::from_fn(|| engine.video().try_next_decoded_frame(&decoder)).collect();
    assert_eq!(decoded.len(), packets.len());
    assert_eq!(decoder.metrics().frames_output, packets.len() as u64);
    assert_eq!(decoder.metrics().frames_dropped, 0);

    println!(
        "Portal format={:?} size={}x{} source_frames={} encoded_packets={} decoded_frames={} Vulkan frames={} host_pointer_source_bytes={} host_pointer_cache_hits={} upload_bytes={} processor_readback_bytes={} encoder={encoder_backend:?} encoder_source_read_bytes={} encoder_gpu_readback_bytes={} encoder_packets={} encoder_skipped={} encoder_drops={} decoder={:?} host_pointer_fallback={:?}",
        captured_format.unwrap().0,
        decoded[0].metadata().format.width,
        decoded[0].metadata().format.height,
        source_frames_submitted,
        packets.len(),
        decoded.len(),
        vulkan_frames,
        vulkan_host_pointer_source_bytes,
        vulkan_host_pointer_cache_hits,
        vulkan_upload_bytes,
        vulkan_readback_bytes,
        encoder_metrics.source_bytes_read,
        encoder_metrics.gpu_readback_bytes,
        encoder_metrics.frames_output,
        encoder_metrics.frames_skipped,
        encoder_metrics.frames_dropped,
        decoder.backend(),
        vulkan_host_pointer_fallback_reason,
    );
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PortalAudioSoakFootprint {
    resident_kib: u64,
    threads: usize,
    descriptors: usize,
    thread_names: Vec<String>,
    descriptor_targets: Vec<String>,
}

fn portal_audio_soak_footprint() -> PortalAudioSoakFootprint {
    let status = fs::read_to_string("/proc/self/status")
        .expect("Linux process status should be readable during the Portal/audio soak");
    let resident_kib = status
        .lines()
        .find_map(|line| {
            let value = line.strip_prefix("VmRSS:")?;
            value.split_whitespace().next()?.parse().ok()
        })
        .expect("Linux process status should report VmRSS");
    let mut thread_names = fs::read_dir("/proc/self/task")
        .expect("Linux process thread table should be readable")
        .filter_map(Result::ok)
        .filter_map(|entry| fs::read_to_string(entry.path().join("comm")).ok())
        .map(|name| name.trim().to_owned())
        .collect::<Vec<_>>();
    thread_names.sort();
    let threads = thread_names.len();
    let mut descriptor_targets = fs::read_dir("/proc/self/fd")
        .expect("Linux process descriptor table should be readable")
        .filter_map(Result::ok)
        .filter_map(|entry| fs::read_link(entry.path()).ok())
        .map(|target| target.to_string_lossy().into_owned())
        .filter(|target| target != "/proc/self/fd")
        .collect::<Vec<_>>();
    descriptor_targets.sort();
    let descriptors = descriptor_targets.len();
    PortalAudioSoakFootprint {
        resident_kib,
        threads,
        descriptors,
        thread_names,
        descriptor_targets,
    }
}

fn portal_session_added_descriptors(
    before: &PortalAudioSoakFootprint,
    after: &PortalAudioSoakFootprint,
) -> Vec<String> {
    let mut unmatched_before = before.descriptor_targets.clone();
    let mut added = Vec::new();
    for target in &after.descriptor_targets {
        if let Some(index) = unmatched_before
            .iter()
            .position(|baseline| baseline == target)
        {
            unmatched_before.remove(index);
        } else {
            added.push(target.clone());
        }
    }
    assert!(
        unmatched_before.is_empty(),
        "capture closed a descriptor that predated the session: {unmatched_before:?}"
    );
    added
}

#[test]
#[ignore = "15-minute live KDE monitor Portal + PipeWire sink-monitor soak; select one monitor in the Portal and set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK"]
fn portal_monitor_and_sink_monitor_soak_stays_bounded_and_reports_common_clock_sync() {
    use std::thread;

    let sink = std::env::var("SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK")
        .expect("set SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK to an Audio/Sink id or name");
    let soak_seconds = std::env::var("SUPERIORTEAMS_SCREEN_AUDIO_SOAK_SECONDS")
        .map(|value| {
            value
                .parse::<u64>()
                .expect("SUPERIORTEAMS_SCREEN_AUDIO_SOAK_SECONDS must be an integer")
        })
        .unwrap_or(15 * 60);
    assert!(
        soak_seconds > 0,
        "screen/audio soak duration must be greater than zero"
    );

    let engine = MediaEngine::for_host();
    let adapters = NativePlatformAdapters;
    let before = portal_audio_soak_footprint();
    let mut capture = engine
        .screen_sharing()
        .start_capture_with_system_audio(
            &adapters,
            "linux-portal-monitor-system-audio-soak",
            LinuxPortalScreenCaptureRequest {
                selection: LinuxPortalSourceSelection::Monitor,
            },
            LinuxPipeWireAudioCaptureRequest {
                target_object: sink.clone(),
            },
        )
        .expect("select a monitor in the KDE picker to start the synchronized soak");

    let deadline = Instant::now() + Duration::from_secs(soak_seconds);
    let audio_signal_deadline = Instant::now() + Duration::from_secs(15);
    let mut next_report = Instant::now() + Duration::from_secs(soak_seconds.min(300));
    let mut audio_timestamps = VecDeque::with_capacity(64);
    let mut frames_consumed = 0_u64;
    let mut blocks_consumed = 0_u64;
    let mut peak_absolute_sample_f32 = 0.0_f32;
    let mut non_silent_audio_observed = false;
    let mut sync_pairs_observed = 0_u64;
    let mut first_audio_timestamp_ns = None;
    let mut latest_audio_timestamp_ns = None;
    let mut first_video_timestamp_ns = None;
    let mut latest_video_timestamp_ns = None;
    let mut footprint_samples = vec![before.clone()];

    eprintln!(
        "PORTAL_AUDIO_SOAK_STARTED sink={sink:?} seconds={soak_seconds} footprint={before:?}"
    );
    while Instant::now() < deadline {
        let mut consumed_media = false;
        while let Some(block) = capture.try_next_system_audio_block() {
            let metadata = block.metadata();
            peak_absolute_sample_f32 = block
                .samples()
                .iter()
                .copied()
                .fold(peak_absolute_sample_f32, |peak, sample| {
                    peak.max(sample.abs())
                });
            non_silent_audio_observed |= peak_absolute_sample_f32 > 0.0001;
            first_audio_timestamp_ns.get_or_insert(metadata.timestamp_ns);
            latest_audio_timestamp_ns = Some(metadata.timestamp_ns);
            audio_timestamps.push_back(metadata);
            if audio_timestamps.len() > 64 {
                audio_timestamps.pop_front();
            }
            blocks_consumed += 1;
            consumed_media = true;
            drop(block);
        }

        if let Some(frame) = capture
            .try_next_screen_frame()
            .expect("Portal monitor session should stay connected during the soak")
        {
            let metadata = frame.metadata().clone();
            first_video_timestamp_ns.get_or_insert(metadata.timestamp_ns);
            latest_video_timestamp_ns = Some(metadata.timestamp_ns);
            if let Some(audio) = audio_timestamps.back().copied()
                && capture
                    .observe_synchronization_pair(audio, &metadata)
                    .is_ok()
            {
                sync_pairs_observed += 1;
            }
            frames_consumed += 1;
            consumed_media = true;
            drop(frame);
        }

        if !consumed_media {
            thread::sleep(Duration::from_millis(2));
        }
        if !non_silent_audio_observed && Instant::now() >= audio_signal_deadline {
            capture
                .stop()
                .expect("silent screen/audio preflight should still stop both streams cleanly");
            panic!(
                "system-audio sink monitor stayed silent for the first 15 seconds: peak_absolute_sample_f32={peak_absolute_sample_f32}"
            );
        }
        if Instant::now() >= next_report {
            let footprint = portal_audio_soak_footprint();
            footprint_samples.push(footprint.clone());
            eprintln!(
                "PORTAL_AUDIO_SOAK_SAMPLE elapsed_seconds={} frames={frames_consumed} audio_blocks={blocks_consumed} peak_absolute_sample_f32={peak_absolute_sample_f32} sync_pairs={sync_pairs_observed} audio_timestamps_ns={first_audio_timestamp_ns:?}..{latest_audio_timestamp_ns:?} video_timestamps_ns={first_video_timestamp_ns:?}..{latest_video_timestamp_ns:?} screen={:?} audio={:?} sync={:?} footprint={footprint:?}",
                soak_seconds - deadline.saturating_duration_since(Instant::now()).as_secs(),
                capture.screen().metrics(),
                capture.system_audio().metrics(),
                capture.synchronization_metrics()
            );
            next_report += Duration::from_secs(soak_seconds.min(300));
        }
    }

    capture
        .stop()
        .expect("Portal and PipeWire streams should stop cleanly after the soak");
    while let Some(block) = capture.try_next_system_audio_block() {
        drop(block);
    }
    while let Some(frame) = capture
        .try_next_screen_frame()
        .expect("stopped Portal session should remain drainable")
    {
        drop(frame);
    }

    let screen_metrics = capture.screen().metrics();
    let audio_metrics = capture.system_audio().metrics();
    let sync_metrics = capture.synchronization_metrics();
    drop(capture);
    let after = portal_audio_soak_footprint();
    footprint_samples.push(after.clone());
    let rss_delta_kib = i128::from(after.resident_kib) - i128::from(before.resident_kib);
    eprintln!(
        "PORTAL_AUDIO_SOAK_FINISHED frames={frames_consumed} audio_blocks={blocks_consumed} peak_absolute_sample_f32={peak_absolute_sample_f32} sync_pairs={sync_pairs_observed} rss_delta_kib={rss_delta_kib} screen={screen_metrics:?} audio={audio_metrics:?} sync={sync_metrics:?} footprint_samples={footprint_samples:?}"
    );

    assert!(frames_consumed > 0, "screen={screen_metrics:?}");
    assert!(blocks_consumed > 0, "audio={audio_metrics:?}");
    assert!(
        peak_absolute_sample_f32 > 0.0001,
        "system-audio sink monitor stayed silent during the soak: peak_absolute_sample_f32={peak_absolute_sample_f32}"
    );
    assert!(sync_pairs_observed > 0, "sync={sync_metrics:?}");
    assert_eq!(screen_metrics.queue_dropped_oldest, 0, "{screen_metrics:?}");
    assert_eq!(
        screen_metrics.release_queue_overflows, 0,
        "{screen_metrics:?}"
    );
    assert_eq!(screen_metrics.frame_copy_failures, 0, "{screen_metrics:?}");
    assert_eq!(
        screen_metrics.native_buffers_held, screen_metrics.native_buffers_released,
        "{screen_metrics:?}"
    );
    assert_eq!(
        screen_metrics.timestamp_pipewire_clock_buffers
            + screen_metrics.timestamp_host_monotonic_fallback_buffers,
        screen_metrics.frames_received,
        "every Portal frame must use a timestamp in the shared monotonic domain: {screen_metrics:?}"
    );
    assert_eq!(audio_metrics.queue_overflows, 0, "{audio_metrics:?}");
    assert_eq!(
        audio_metrics.buffer_pool_starvations, 0,
        "{audio_metrics:?}"
    );
    assert_eq!(
        audio_metrics.release_queue_overflows, 0,
        "{audio_metrics:?}"
    );
    assert_eq!(audio_metrics.malformed_buffers, 0, "{audio_metrics:?}");
    assert_eq!(
        audio_metrics.native_buffers_held, audio_metrics.native_buffers_released,
        "{audio_metrics:?}"
    );
    assert!(
        sync_metrics.clock_domain_mismatches == 0,
        "screen/audio timestamps were reported in different clock domains: {sync_metrics:?}"
    );
    assert_eq!(
        sync_metrics.timestamp_regressions, 0,
        "audio/video timestamps regressed: {sync_metrics:?}"
    );
    assert!(
        sync_metrics.max_absolute_skew_ns <= 500_000_000,
        "audio/video skew exceeded 500 ms: {sync_metrics:?}"
    );
    assert!(
        sync_metrics.max_jitter_ns <= 500_000_000,
        "audio/video skew jitter exceeded 500 ms: {sync_metrics:?}"
    );
    let minimum_timestamp_advance_ns = soak_seconds.saturating_mul(800_000_000);
    assert!(
        latest_video_timestamp_ns
            .unwrap_or_default()
            .saturating_sub(first_video_timestamp_ns.unwrap_or_default())
            >= minimum_timestamp_advance_ns,
        "Portal video timestamp did not advance with the soak duration: {first_video_timestamp_ns:?}..{latest_video_timestamp_ns:?}"
    );
    assert!(
        latest_audio_timestamp_ns
            .unwrap_or_default()
            .saturating_sub(first_audio_timestamp_ns.unwrap_or_default())
            >= minimum_timestamp_advance_ns,
        "PipeWire audio timestamp did not advance with the soak duration: {first_audio_timestamp_ns:?}..{latest_audio_timestamp_ns:?}"
    );
    assert_eq!(
        before.thread_names, after.thread_names,
        "{footprint_samples:?}"
    );
    let added_descriptors = portal_session_added_descriptors(&before, &after);
    assert_eq!(
        added_descriptors
            .iter()
            .filter(|target| target.as_str() == "anon_inode:[eventfd]")
            .count(),
        1,
        "the first Portal request may initialize one process-global async eventfd: {added_descriptors:?}"
    );
    assert_eq!(
        added_descriptors
            .iter()
            .filter(|target| target.as_str() == "anon_inode:[eventpoll]")
            .count(),
        1,
        "the first Portal request may initialize one process-global async poller: {added_descriptors:?}"
    );
    assert_eq!(
        added_descriptors
            .iter()
            .filter(|target| target.starts_with("socket:["))
            .count(),
        1,
        "the first Portal request may retain one process-global socket: {added_descriptors:?}"
    );
    assert_eq!(
        added_descriptors.len(),
        3,
        "unexpected session descriptors remained after Portal/PipeWire shutdown: {added_descriptors:?}"
    );
}

#[test]
#[ignore = "requires PipeWire restart during active screen capture and a new Portal consent selection"]
fn active_portal_capture_requests_a_new_session_after_pipewire_restart() {
    let result = capture_portal_screencast(Duration::from_secs(20))
        .expect("select a source again after PipeWire restarts");
    assert_eq!(result.metrics.recovery_attempts, 1);
    assert!(result.metrics.frames_received > 0);
    assert!(!result.frames.is_empty());
}
