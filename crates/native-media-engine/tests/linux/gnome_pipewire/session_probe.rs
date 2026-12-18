#![cfg(target_os = "linux")]

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::collect_host_report;

#[test]
#[ignore = "requires a live GNOME Wayland session with native PipeWire and the GNOME Portal"]
fn live_gnome_wayland_pipewire_profile_is_selected_from_native_probes() {
    let report = collect_host_report();
    let session = report.records_for(ResourceKind::Session).next().unwrap();
    let compositor = report.records_for(ResourceKind::Compositor).next().unwrap();
    let portal = report
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "xdg-desktop-portal/pipewire")
        .unwrap();
    let pipewire = report
        .records_for(ResourceKind::MediaServer)
        .find(|record| record.backend == "pipewire")
        .unwrap();

    assert_eq!(session.evidence, EvidenceLevel::Probed);
    assert_eq!(session.facts["session"], "Wayland");
    assert_eq!(session.facts["environment_consistency"], "consistent");
    assert_eq!(session.facts["media_profile"], "gnome_pipewire");
    assert_eq!(session.facts["media_profile_selection"], "selected");
    assert!(
        session.facts["wayland_protocols"]
            .split(',')
            .any(|protocol| protocol == "wl_compositor")
    );

    assert_eq!(compositor.evidence, EvidenceLevel::Probed);
    assert_eq!(compositor.facts["family"], "Gnome");

    assert_eq!(portal.evidence, EvidenceLevel::Advertised);
    assert_eq!(portal.facts["configured_screencast_backend"], "gnome");
    assert_eq!(
        portal.facts["screencast_backend_service"],
        "org.freedesktop.impl.portal.desktop.gnome"
    );
    assert_eq!(portal.facts["screencast_backend_service_state"], "present");
    assert!(
        portal.facts["screencast_interface_version"]
            .parse::<u32>()
            .unwrap()
            > 0
    );

    assert_eq!(pipewire.evidence, EvidenceLevel::Probed);
    assert!(!pipewire.facts["server_name"].is_empty());
    assert!(!pipewire.facts["server_version"].is_empty());
}
