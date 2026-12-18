use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::linux_model::{
    LinuxRuntimeSnapshot, LinuxScreenCaptureBackend, PortalCaptureFailureStage,
    PortalCaptureOutcome, Probe, build_report, select_linux_screen_capture_route,
};

fn wayland_with_portal() -> LinuxRuntimeSnapshot {
    LinuxRuntimeSnapshot {
        wayland_connection: Probe::Connected(()),
        portal_service: Probe::Connected(()),
        portal_screencast_interface: Probe::Connected(5),
        ..Default::default()
    }
}

#[test]
fn wayland_selects_portal_but_waits_for_user_consent() {
    let route = select_linux_screen_capture_route(&wayland_with_portal());

    assert_eq!(
        route.backend,
        Some(LinuxScreenCaptureBackend::PortalPipeWire)
    );
    assert_eq!(route.evidence, EvidenceLevel::Advertised);
    assert!(route.requires_user_consent);
    assert_eq!(route.cpu_readback, None);
    assert!(!route.reason.unwrap().is_empty());
}

#[test]
fn xorg_session_has_no_capture_route_even_when_the_portal_is_available() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: Probe::Unavailable("no Wayland endpoint".into()),
        environment_hints: [("XDG_SESSION_TYPE".into(), "x11".into())].into(),
        ..wayland_with_portal()
    };
    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(route.backend, None);
    assert!(route.reason.unwrap().contains("requires Wayland"));
}

#[test]
fn wayland_requires_an_available_screencast_portal() {
    let snapshot = LinuxRuntimeSnapshot {
        portal_service: Probe::Unavailable("no Portal service".into()),
        portal_screencast_interface: Probe::NotAttempted,
        ..wayland_with_portal()
    };

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(route.backend, None);
    assert_eq!(route.evidence, EvidenceLevel::Failed);
    assert!(route.reason.unwrap().contains("Portal is required"));
}

#[test]
fn portal_progression_only_becomes_active_after_a_frame_arrives() {
    let mut snapshot = wayland_with_portal();
    snapshot.portal_capture = PortalCaptureOutcome::SessionCreated;
    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(
        route.backend,
        Some(LinuxScreenCaptureBackend::PortalPipeWire)
    );
    assert_eq!(route.evidence, EvidenceLevel::Probed);
    assert!(!route.requires_user_consent);

    snapshot.portal_capture = PortalCaptureOutcome::StreamStarted {
        pipewire_node_id: 81,
        first_frame_received: false,
    };
    assert_eq!(
        select_linux_screen_capture_route(&snapshot).evidence,
        EvidenceLevel::Probed
    );

    snapshot.portal_capture = PortalCaptureOutcome::StreamStarted {
        pipewire_node_id: 81,
        first_frame_received: true,
    };
    assert_eq!(
        select_linux_screen_capture_route(&snapshot).evidence,
        EvidenceLevel::Active
    );
}

#[test]
fn portal_cancel_denial_revocation_and_transport_errors_are_distinct_and_fail_closed() {
    let cases = [
        (
            PortalCaptureOutcome::Cancelled,
            EvidenceLevel::Unknown,
            "cancelled",
        ),
        (
            PortalCaptureOutcome::PermissionDenied("user denied".into()),
            EvidenceLevel::Failed,
            "permission denied",
        ),
        (
            PortalCaptureOutcome::RemoteFdUnavailable("portal returned no FD".into()),
            EvidenceLevel::Failed,
            "remote FD unavailable",
        ),
        (
            PortalCaptureOutcome::InvalidStream("missing node id".into()),
            EvidenceLevel::Failed,
            "invalid stream",
        ),
        (
            PortalCaptureOutcome::StreamStarted {
                pipewire_node_id: 0,
                first_frame_received: true,
            },
            EvidenceLevel::Failed,
            "invalid PipeWire node id",
        ),
        (
            PortalCaptureOutcome::PermissionRevoked,
            EvidenceLevel::Failed,
            "permission was revoked",
        ),
        (
            PortalCaptureOutcome::Failed {
                stage: PortalCaptureFailureStage::CreateStream,
                reason: "PipeWire rejected format".into(),
            },
            EvidenceLevel::Failed,
            "CreateStream failed",
        ),
    ];

    for (outcome, evidence, expected_reason) in cases {
        let mut snapshot = wayland_with_portal();
        snapshot.portal_capture = outcome;
        let route = select_linux_screen_capture_route(&snapshot);
        assert_eq!(route.backend, None, "{expected_reason}");
        assert_eq!(route.evidence, evidence, "{expected_reason}");
        assert!(
            route.reason.unwrap().to_ascii_lowercase().contains(
                &expected_reason
                    .replace("CreateStream", "createstream")
                    .to_ascii_lowercase()
            ),
            "{expected_reason}"
        );
    }
}

#[test]
fn wayland_rejects_an_unsupported_screencast_interface_version() {
    let mut snapshot = wayland_with_portal();
    snapshot.portal_screencast_interface = Probe::Connected(0);

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(route.backend, None);
    assert_eq!(route.evidence, EvidenceLevel::Failed);
    assert!(route.reason.unwrap().contains("unsupported version 0"));
}

#[test]
fn headless_or_unknown_session_has_no_screen_capture_candidate() {
    for snapshot in [
        LinuxRuntimeSnapshot {
            wayland_connection: Probe::Unavailable("no endpoint".into()),
            ..Default::default()
        },
        LinuxRuntimeSnapshot::default(),
    ] {
        let route = select_linux_screen_capture_route(&snapshot);
        assert_eq!(route.backend, None);
        assert_eq!(route.evidence, EvidenceLevel::Unknown);
    }
}

#[test]
fn active_portal_report_includes_the_pipewire_node_and_frame_evidence() {
    let mut snapshot = wayland_with_portal();
    snapshot.portal_capture = PortalCaptureOutcome::StreamStarted {
        pipewire_node_id: 41,
        first_frame_received: true,
    };

    let report = build_report(&snapshot, "x86_64");
    let portal_record = report
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "xdg-desktop-portal/pipewire")
        .unwrap();
    let route_record = report
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "linux-capture-route")
        .unwrap();
    assert_eq!(portal_record.evidence, EvidenceLevel::Active);
    assert_eq!(portal_record.facts["pipewire_node_id"], "41");
    assert_eq!(route_record.facts["route_is_active"], "true");
}
