use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::linux_model::{
    Desktop, LinuxRuntimeSnapshot, Probe, build_report, classify_linux_compositor,
};

#[test]
fn gnome_dbus_owner_confirms_compositor_even_without_environment_hints() {
    let compositor = classify_linux_compositor(true, false, false, &[]);
    assert_eq!(compositor, Probe::Connected(Desktop::Gnome));

    let snapshot = LinuxRuntimeSnapshot {
        compositor_probe: compositor,
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let record = report.records_for(ResourceKind::Compositor).next().unwrap();
    assert_eq!(record.evidence, EvidenceLevel::Probed);
    assert_eq!(record.facts["family"], "Gnome");
}

#[test]
fn gnome_shell_owner_also_confirms_gnome() {
    assert_eq!(
        classify_linux_compositor(false, true, false, &[]),
        Probe::Connected(Desktop::Gnome)
    );
}

#[test]
fn kwin_dbus_owner_confirms_kde() {
    assert_eq!(
        classify_linux_compositor(false, false, true, &[]),
        Probe::Connected(Desktop::Kde)
    );
}

#[test]
fn wlroots_protocols_are_only_advertised_without_a_dbus_owner() {
    for protocol in ["zwlr_screencopy_manager_v1", "zwlr_output_manager_v1"] {
        assert_eq!(
            classify_linux_compositor(false, false, false, &[protocol.to_owned()]),
            Probe::Advertised(Desktop::Wlroots)
        );
    }
}

#[test]
fn desktop_environment_names_do_not_confirm_a_compositor() {
    assert_eq!(
        classify_linux_compositor(false, false, false, &[]),
        Probe::NotAttempted
    );
}

#[test]
fn confirmed_dbus_owner_takes_precedence_over_wlroots_protocol_hint() {
    assert_eq!(
        classify_linux_compositor(
            false,
            false,
            true,
            &["zwlr_screencopy_manager_v1".to_owned()]
        ),
        Probe::Connected(Desktop::Kde)
    );
}
