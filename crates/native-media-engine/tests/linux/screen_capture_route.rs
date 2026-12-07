use std::collections::BTreeMap;

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::linux_model::{
    LinuxRuntimeSnapshot, LinuxScreenCaptureBackend, PortalCaptureFailureStage,
    PortalCaptureOutcome, Probe, build_report, select_linux_screen_capture_route,
};

fn wayland_with_portal() -> LinuxRuntimeSnapshot {
    LinuxRuntimeSnapshot {
        wayland_connection: Probe::Connected(()),
        x11_connection: Probe::Unavailable("no X server".into()),
        portal_service: Probe::Connected(()),
        portal_screencast_interface: Probe::Connected(5),
        ..Default::default()
    }
}

fn native_x11_without_portal() -> LinuxRuntimeSnapshot {
    LinuxRuntimeSnapshot {
        wayland_connection: Probe::Unavailable("no Wayland compositor".into()),
        x11_connection: Probe::Connected(()),
        xwayland_server_marker: Probe::Connected(false),
        portal_service: Probe::Unavailable("portal service has no owner".into()),
        portal_screencast_interface: Probe::Unavailable("portal is unavailable".into()),
        ..Default::default()
    }
}

fn extension(name: &str, available: bool) -> (String, Probe<bool>) {
    (name.into(), Probe::Connected(available))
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
fn wayland_never_uses_direct_x11_even_if_x11_extensions_are_available() {
    let mut snapshot = wayland_with_portal();
    snapshot.portal_service = Probe::Unavailable("portal service not installed".into());
    snapshot.portal_screencast_interface =
        Probe::Unavailable("ScreenCast interface unavailable".into());
    snapshot.x11_connection = Probe::Connected(());
    snapshot.xwayland_server_marker = Probe::Connected(true);
    snapshot.x11_extensions = [
        extension("Composite", true),
        extension("MIT-SHM", true),
        extension("DAMAGE", true),
    ]
    .into_iter()
    .collect();

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(route.backend, None);
    assert_eq!(route.evidence, EvidenceLevel::Failed);
    assert!(route.reason.unwrap().contains("Portal is required"));
}

#[test]
fn xwayland_is_treated_as_wayland_for_capture_privacy() {
    let mut snapshot = wayland_with_portal();
    snapshot.x11_connection = Probe::Connected(());
    snapshot.xwayland_server_marker = Probe::Connected(true);
    snapshot.portal_service = Probe::Unavailable("portal missing".into());
    snapshot.portal_screencast_interface = Probe::Unavailable("ScreenCast missing".into());

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(route.backend, None);
    assert!(route.reason.unwrap().contains("Portal is required"));
}

#[test]
fn mixed_wayland_and_native_x11_still_requires_portal_capture() {
    let mut snapshot = wayland_with_portal();
    snapshot.x11_connection = Probe::Connected(());
    snapshot.xwayland_server_marker = Probe::Connected(false);
    snapshot.portal_service = Probe::Unavailable("portal missing".into());
    snapshot.portal_screencast_interface = Probe::Unavailable("ScreenCast missing".into());

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(route.backend, None);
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
fn native_x11_prefers_portal_when_the_interface_is_available() {
    let mut snapshot = native_x11_without_portal();
    snapshot.portal_service = Probe::Connected(());
    snapshot.portal_screencast_interface = Probe::Connected(5);
    snapshot.x11_extensions = [extension("Composite", true), extension("MIT-SHM", true)]
        .into_iter()
        .collect();

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(
        route.backend,
        Some(LinuxScreenCaptureBackend::PortalPipeWire)
    );
    assert!(route.requires_user_consent);
    assert_eq!(route.evidence, EvidenceLevel::Advertised);
}

#[test]
fn native_x11_uses_direct_route_when_portal_interface_or_version_is_missing() {
    let cases = [
        Probe::Unavailable("ScreenCast interface missing".into()),
        Probe::Connected(0),
    ];
    for interface in cases {
        let mut snapshot = native_x11_without_portal();
        snapshot.portal_service = Probe::Connected(());
        snapshot.portal_screencast_interface = interface;
        let route = select_linux_screen_capture_route(&snapshot);
        assert_eq!(
            route.backend,
            Some(LinuxScreenCaptureBackend::X11RootCpuReadback)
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
fn native_x11_requires_portal_availability_probe_before_selecting_direct_capture() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: Probe::Unavailable("no Wayland compositor".into()),
        x11_connection: Probe::Connected(()),
        xwayland_server_marker: Probe::Connected(false),
        ..Default::default()
    };

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(route.backend, None);
    assert_eq!(route.evidence, EvidenceLevel::Unknown);
    assert!(
        route
            .reason
            .unwrap()
            .contains("availability has not been probed")
    );
}

#[test]
fn native_x11_uses_composite_and_shm_as_an_unproven_cpu_readback_candidate() {
    let mut snapshot = native_x11_without_portal();
    snapshot.x11_extensions = [
        extension("Composite", true),
        extension("MIT-SHM", true),
        extension("DAMAGE", true),
        extension("XFIXES", true),
    ]
    .into_iter()
    .collect::<BTreeMap<_, _>>();

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(
        route.backend,
        Some(LinuxScreenCaptureBackend::X11CompositeSharedMemory)
    );
    assert_eq!(route.evidence, EvidenceLevel::Advertised);
    assert_eq!(route.cpu_readback, Some(true));
    assert!(route.damage_tracking);
    assert!(route.cursor_tracking);
    assert!(route.reason.unwrap().contains("has not been started"));
}

#[test]
fn native_x11_without_mitshm_marks_composite_route_as_cpu_readback() {
    let mut snapshot = native_x11_without_portal();
    snapshot.x11_extensions = [
        extension("Composite", true),
        extension("MIT-SHM", false),
        extension("DAMAGE", false),
        extension("XFIXES", false),
    ]
    .into_iter()
    .collect();

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(
        route.backend,
        Some(LinuxScreenCaptureBackend::X11CompositeCpuReadback)
    );
    assert_eq!(route.cpu_readback, Some(true));
    assert!(!route.damage_tracking);
    assert!(!route.cursor_tracking);
}

#[test]
fn native_x11_without_composite_uses_an_explicit_root_image_readback_candidate() {
    let mut snapshot = native_x11_without_portal();
    snapshot.x11_extensions = [
        extension("Composite", false),
        extension("MIT-SHM", true),
        extension("DAMAGE", true),
        extension("XFIXES", true),
    ]
    .into_iter()
    .collect();

    let route = select_linux_screen_capture_route(&snapshot);
    assert_eq!(
        route.backend,
        Some(LinuxScreenCaptureBackend::X11RootCpuReadback)
    );
    assert_eq!(route.cpu_readback, Some(true));
    assert!(route.damage_tracking);
    assert!(route.cursor_tracking);
}

#[test]
fn native_x11_does_not_bypass_a_cancelled_or_denied_portal_picker() {
    let mut snapshot = native_x11_without_portal();
    snapshot.portal_service = Probe::Connected(());
    snapshot.portal_screencast_interface = Probe::Connected(5);

    for outcome in [
        PortalCaptureOutcome::Cancelled,
        PortalCaptureOutcome::PermissionDenied("denied by user".into()),
        PortalCaptureOutcome::PermissionRevoked,
    ] {
        snapshot.portal_capture = outcome;
        let route = select_linux_screen_capture_route(&snapshot);
        assert_eq!(route.backend, None);
    }
}

#[test]
fn headless_or_unknown_session_has_no_screen_capture_candidate() {
    for snapshot in [
        LinuxRuntimeSnapshot {
            wayland_connection: Probe::Unavailable("no endpoint".into()),
            x11_connection: Probe::Unavailable("no endpoint".into()),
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
fn reports_expose_route_candidate_and_never_mark_unstarted_x11_as_active() {
    let mut snapshot = native_x11_without_portal();
    snapshot.x11_extensions = [extension("Composite", true), extension("MIT-SHM", true)]
        .into_iter()
        .collect();

    let report = build_report(&snapshot, "x86_64");
    let record = report
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "linux-capture-route")
        .unwrap();
    assert_eq!(record.evidence, EvidenceLevel::Advertised);
    assert_eq!(record.facts["selected_backend"], "x11-composite-mitshm");
    assert_eq!(record.facts["cpu_readback"], "true");
    assert_eq!(record.facts["route_is_active"], "false");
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
