#![cfg(target_os = "linux")]

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_engine::{MediaEngine, MicrophoneAccess};
use superiorteams_media_platform::collect_host_report;
use superiorteams_media_platform::linux_model::{
    LinuxRuntimeSnapshot, PipeWireServerIdentity, Probe, build_report,
};

#[test]
#[ignore = "requires a live PipeWire registry; this is a desktop integration check, not a headless CI test"]
fn microphone_inventory_reads_pipewire_registry_without_starting_a_stream() {
    let devices = MediaEngine::for_host()
        .devices()
        .discover_devices(MicrophoneAccess)
        .expect("PipeWire registry inventory should connect to the current session");
    assert!(
        devices
            .iter()
            .all(|node| node.media_class == "Audio/Source")
    );
}

#[test]
fn empty_registry_is_distinct_from_a_refused_server_connection() {
    let empty_registry = LinuxRuntimeSnapshot {
        pipewire_server: Probe::Connected(()),
        pipewire_server_identity: Probe::Connected(PipeWireServerIdentity {
            name: "pipewire-0".into(),
            version: "1.6.12".into(),
        }),
        ..Default::default()
    };
    let server = build_report(&empty_registry, "aarch64")
        .records_for(ResourceKind::MediaServer)
        .find(|record| record.backend == "pipewire")
        .unwrap()
        .clone();
    assert_eq!(server.evidence, EvidenceLevel::Probed);
    assert_eq!(server.reason, None);
    assert_eq!(server.facts["server_name"], "pipewire-0");
    assert!(!server.facts.keys().any(|key| key.starts_with("node_")));

    let refused = LinuxRuntimeSnapshot {
        pipewire_server: Probe::Unavailable("connection refused".into()),
        pipewire_server_identity: Probe::Unavailable("connection refused".into()),
        ..Default::default()
    };
    let server = build_report(&refused, "aarch64")
        .records_for(ResourceKind::MediaServer)
        .find(|record| record.backend == "pipewire")
        .unwrap()
        .clone();
    assert_eq!(server.evidence, EvidenceLevel::Failed);
    assert_eq!(server.reason.as_deref(), Some("connection refused"));
}

#[test]
#[ignore = "requires a live KDE Plasma Wayland session with PipeWire"]
fn live_kde_wayland_pipewire_session_is_identified_from_native_probes() {
    let report = collect_host_report();
    let session = report.records_for(ResourceKind::Session).next().unwrap();
    let compositor = report.records_for(ResourceKind::Compositor).next().unwrap();
    let portal = report
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "xdg-desktop-portal/pipewire")
        .unwrap();
    let pipewire = report
        .records_for(ResourceKind::MediaServer)
        .find(|record| record.backend.contains("pipewire"))
        .unwrap();

    assert!(matches!(
        session.facts["session"].as_str(),
        "Wayland" | "XWayland" | "Mixed"
    ));
    assert_eq!(session.facts["environment_consistency"], "consistent");
    assert!(
        session.facts["wayland_protocols"]
            .split(',')
            .any(|p| p == "wl_compositor")
    );
    assert!(
        session.facts["wayland_protocols"]
            .split(',')
            .any(|p| p == "xdg_wm_base")
    );
    assert_eq!(compositor.evidence, EvidenceLevel::Probed);
    assert_eq!(compositor.facts["family"], "Kde");
    assert_eq!(portal.facts["screencast_interface_version"], "6");
    assert_eq!(portal.facts["configured_screencast_backend"], "kde");
    assert_eq!(portal.facts["screencast_backend_service_state"], "present");
    assert_eq!(portal.facts["capture_outcome"], "not_attempted");
    assert_eq!(pipewire.evidence, EvidenceLevel::Probed);
    assert!(!pipewire.facts["server_name"].is_empty());
    assert!(!pipewire.facts["server_version"].is_empty());
    assert!(pipewire.facts.keys().any(|key| key.starts_with("node_")));
}
