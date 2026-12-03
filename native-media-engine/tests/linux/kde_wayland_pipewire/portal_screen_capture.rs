#![cfg(target_os = "linux")]

use std::time::Duration;

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::capture_portal_screencast;
use superiorteams_media_platform::linux_model::{
    LinuxRuntimeSnapshot, PortalCaptureFailureStage, PortalCaptureOutcome, Probe, build_report,
};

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

    assert_ne!(metrics.pipewire_node_id, 0);
    assert!(metrics.frames_received > 0);
    assert!(metrics.payload_bytes_received > 0);
    assert!(metrics.width > 0);
    assert!(metrics.height > 0);
    assert_eq!(
        result.frames.len() as u64 + metrics.queue_dropped_oldest,
        metrics.cpu_frames_copied
    );
    for frame in result.frames {
        assert_eq!(frame.metadata().format.width, metrics.width);
        assert_eq!(frame.metadata().format.height, metrics.height);
        assert!(frame.cpu_bytes().is_some());
    }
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
