#![cfg(target_os = "linux")]

use superiorteams_media_core::capability::ResourceKind;
use superiorteams_media_platform::linux_model::{
    LinuxRuntimeSnapshot, PortalBackend, PortalBackendCandidate, Probe, build_report,
    select_screencast_portal_backend,
};

fn candidate(id: &str, service_name: &str, supports_screencast: bool) -> PortalBackendCandidate {
    PortalBackendCandidate {
        backend: PortalBackend {
            id: id.to_owned(),
            service_name: service_name.to_owned(),
        },
        supports_screencast,
    }
}

#[test]
fn interface_specific_preference_overrides_default_and_requires_no_side_effect() {
    let config =
        "[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.ScreenCast=kde;gtk\n".to_owned();
    let candidates = [
        candidate("gtk", "org.freedesktop.impl.portal.desktop.gtk", true),
        candidate("kde", "org.freedesktop.impl.portal.desktop.kde", true),
    ];

    let result = select_screencast_portal_backend(
        Some(&config),
        &candidates,
        &["org.freedesktop.impl.portal.desktop.kde".to_owned()],
    );

    assert_eq!(
        result,
        Probe::Connected(PortalBackend {
            id: "kde".into(),
            service_name: "org.freedesktop.impl.portal.desktop.kde".into(),
        })
    );
}

#[test]
fn default_fallback_skips_installed_backends_without_screencast() {
    let candidates = [
        candidate("file-only", "org.example.portal.file", false),
        candidate("kde", "org.freedesktop.impl.portal.desktop.kde", true),
    ];

    let result = select_screencast_portal_backend(
        Some("[preferred]\ndefault=file-only;kde;gtk\n"),
        &candidates,
        &["org.freedesktop.impl.portal.desktop.kde".to_owned()],
    );

    assert_eq!(
        result,
        Probe::Connected(PortalBackend {
            id: "kde".into(),
            service_name: "org.freedesktop.impl.portal.desktop.kde".into(),
        })
    );
}

#[test]
fn wildcard_uses_lexicographically_first_installed_provider() {
    let candidates = [
        candidate("kde", "org.freedesktop.impl.portal.desktop.kde", true),
        candidate("gtk", "org.freedesktop.impl.portal.desktop.gtk", true),
    ];

    let result = select_screencast_portal_backend(
        Some("[preferred]\ndefault=*\n"),
        &candidates,
        &["org.freedesktop.impl.portal.desktop.gtk".to_owned()],
    );

    assert_eq!(
        result,
        Probe::Connected(PortalBackend {
            id: "gtk".into(),
            service_name: "org.freedesktop.impl.portal.desktop.gtk".into(),
        })
    );
}

#[test]
fn configured_provider_without_dbus_owner_is_advertised_not_active() {
    let result = select_screencast_portal_backend(
        Some("[preferred]\ndefault=kde\n"),
        &[candidate(
            "kde",
            "org.freedesktop.impl.portal.desktop.kde",
            true,
        )],
        &[],
    );

    assert_eq!(
        result,
        Probe::Advertised(PortalBackend {
            id: "kde".into(),
            service_name: "org.freedesktop.impl.portal.desktop.kde".into(),
        })
    );
}

#[test]
fn disabled_or_unavailable_backend_is_reported_without_claiming_support() {
    let candidates = [candidate(
        "kde",
        "org.freedesktop.impl.portal.desktop.kde",
        true,
    )];
    assert_eq!(
        select_screencast_portal_backend(Some("[preferred]\ndefault=none\n"), &candidates, &[]),
        Probe::Unavailable("portals.conf disables the ScreenCast backend".into())
    );
    assert!(matches!(
        select_screencast_portal_backend(Some("[preferred]\ndefault=gtk\n"), &candidates, &[]),
        Probe::Unavailable(_)
    ));
    assert_eq!(
        select_screencast_portal_backend(None, &candidates, &[]),
        Probe::NotAttempted
    );
}

#[test]
fn portal_report_separates_active_backend_service_from_active_capture_stream() {
    let snapshot = LinuxRuntimeSnapshot {
        portal_service: Probe::Connected(()),
        portal_screencast_interface: Probe::Connected(6),
        portal_screencast_backend: Probe::Connected(PortalBackend {
            id: "kde".into(),
            service_name: "org.freedesktop.impl.portal.desktop.kde".into(),
        }),
        ..Default::default()
    };
    let report = build_report(&snapshot, "aarch64");
    let portal = report
        .records_for(ResourceKind::ScreenCapture)
        .find(|record| record.backend == "xdg-desktop-portal/pipewire")
        .unwrap();

    assert_eq!(portal.facts["screencast_interface_version"], "6");
    assert_eq!(portal.facts["configured_screencast_backend"], "kde");
    assert_eq!(
        portal.facts["screencast_backend_service"],
        "org.freedesktop.impl.portal.desktop.kde"
    );
    assert_eq!(portal.facts["screencast_backend_service_state"], "present");
    assert_eq!(portal.facts["capture_outcome"], "not_attempted");
}
