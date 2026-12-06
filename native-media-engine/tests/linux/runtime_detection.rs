use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_platform::linux_model::{
    AudioProbe, AudioServer, CameraProbe, CodecProbe, Desktop, DmaBufProbe, GpuProbe,
    LinuxMediaProfile, LinuxRuntimeSnapshot, LinuxSession, PipeWireNode, PipeWireServerIdentity,
    PortalCaptureOutcome, Probe, build_report, classify_session, select_linux_media_profile,
    session_environment_diagnostics,
};

fn connected() -> Probe<()> {
    Probe::Connected(())
}

fn live_profile_snapshot(desktop: Desktop, audio_server: AudioServer) -> LinuxRuntimeSnapshot {
    LinuxRuntimeSnapshot {
        wayland_connection: connected(),
        x11_connection: Probe::Unavailable("no X11 display connection".into()),
        desktop_hint: desktop,
        environment_hints: [
            ("XDG_SESSION_TYPE".into(), "wayland".into()),
            (
                "XDG_CURRENT_DESKTOP".into(),
                match desktop {
                    Desktop::Kde => "KDE",
                    Desktop::Gnome => "GNOME",
                    _ => "OTHER",
                }
                .into(),
            ),
            ("WAYLAND_DISPLAY".into(), "wayland-0".into()),
        ]
        .into_iter()
        .collect(),
        compositor_probe: Probe::Connected(desktop),
        audio: AudioProbe {
            server: Probe::Connected(audio_server),
            ..LinuxRuntimeSnapshot::default().audio
        },
        ..Default::default()
    }
}

fn record<'a>(
    report: &'a superiorteams_media_core::capability::CapabilityReport,
    resource: ResourceKind,
    backend: &str,
) -> &'a superiorteams_media_core::capability::CapabilityRecord {
    report
        .records_for(resource)
        .find(|record| record.backend.contains(backend))
        .unwrap()
}

#[test]
fn classifies_wayland_from_a_live_connection() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: connected(),
        x11_connection: Probe::Unavailable("no X11 socket".into()),
        ..Default::default()
    };
    assert_eq!(classify_session(&snapshot), LinuxSession::Wayland);
}

#[test]
fn selects_kde_pipewire_from_live_compositor_and_native_server_probes() {
    let snapshot = live_profile_snapshot(Desktop::Kde, AudioServer::PipeWireNative);
    assert_eq!(
        select_linux_media_profile(&snapshot),
        Probe::Connected(LinuxMediaProfile::KdePipeWire)
    );

    let report = build_report(&snapshot, "x86_64");
    let session = record(&report, ResourceKind::Session, "linux-session-probe");
    assert_eq!(session.facts["media_profile"], "kde_pipewire");
    assert_eq!(session.facts["media_profile_selection"], "selected");
}

#[test]
fn classifies_pipewire_pulse_compatibility_as_a_pipewire_profile() {
    let snapshot = live_profile_snapshot(Desktop::Kde, AudioServer::PipeWirePulse);
    assert_eq!(
        select_linux_media_profile(&snapshot),
        Probe::Connected(LinuxMediaProfile::KdePipeWire)
    );
}

#[test]
fn selects_gnome_pulseaudio_only_from_live_native_pulse_identity() {
    let snapshot = live_profile_snapshot(Desktop::Gnome, AudioServer::PulseAudio);
    assert_eq!(
        select_linux_media_profile(&snapshot),
        Probe::Connected(LinuxMediaProfile::GnomePulseAudio)
    );
}

#[test]
fn classifies_all_four_supported_desktop_and_audio_profiles() {
    for (desktop, server, expected) in [
        (
            Desktop::Kde,
            AudioServer::PipeWireNative,
            LinuxMediaProfile::KdePipeWire,
        ),
        (
            Desktop::Kde,
            AudioServer::PulseAudio,
            LinuxMediaProfile::KdePulseAudio,
        ),
        (
            Desktop::Gnome,
            AudioServer::PipeWireNative,
            LinuxMediaProfile::GnomePipeWire,
        ),
        (
            Desktop::Gnome,
            AudioServer::PulseAudio,
            LinuxMediaProfile::GnomePulseAudio,
        ),
    ] {
        assert_eq!(
            select_linux_media_profile(&live_profile_snapshot(desktop, server)),
            Probe::Connected(expected)
        );
    }
}

#[test]
fn refuses_profile_selection_when_live_probes_conflict_with_environment_hints() {
    let mut snapshot = live_profile_snapshot(Desktop::Kde, AudioServer::PipeWireNative);
    snapshot.desktop_hint = Desktop::Gnome;
    assert!(matches!(
        select_linux_media_profile(&snapshot),
        Probe::Failed(reason) if reason.contains("XDG_CURRENT_DESKTOP")
    ));

    let report = build_report(&snapshot, "x86_64");
    let session = record(&report, ResourceKind::Session, "linux-session-probe");
    assert_eq!(session.facts["media_profile"], "unselected:failed");
    assert!(session.facts["media_profile_reason"].contains("XDG_CURRENT_DESKTOP"));
}

#[test]
fn does_not_select_profile_from_environment_hints_or_unidentified_audio() {
    let hinted_only = LinuxRuntimeSnapshot {
        environment_hints: [
            ("XDG_SESSION_TYPE".into(), "wayland".into()),
            ("XDG_CURRENT_DESKTOP".into(), "KDE".into()),
            ("WAYLAND_DISPLAY".into(), "wayland-0".into()),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    assert!(matches!(
        select_linux_media_profile(&hinted_only),
        Probe::Unavailable(_)
    ));

    let mut unknown_audio = live_profile_snapshot(Desktop::Kde, AudioServer::PipeWireNative);
    unknown_audio.audio.server = Probe::Advertised(AudioServer::PipeWireNative);
    assert!(matches!(
        select_linux_media_profile(&unknown_audio),
        Probe::Unavailable(_)
    ));

    let unsupported_audio = live_profile_snapshot(Desktop::Kde, AudioServer::PulseCompatible);
    assert!(matches!(
        select_linux_media_profile(&unsupported_audio),
        Probe::Unavailable(_)
    ));
}

#[test]
fn classifies_native_x11_when_wayland_is_absent() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: Probe::Unavailable("not available".into()),
        x11_connection: connected(),
        xwayland_server_marker: Probe::Connected(false),
        ..Default::default()
    };
    assert_eq!(classify_session(&snapshot), LinuxSession::X11);
}

#[test]
fn classifies_xwayland_only_after_server_and_wayland_probes() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: connected(),
        x11_connection: connected(),
        xwayland_server_marker: Probe::Connected(true),
        ..Default::default()
    };
    assert_eq!(classify_session(&snapshot), LinuxSession::XWayland);
}

#[test]
fn classifies_mixed_native_wayland_and_x11_sessions_without_xwayland() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: connected(),
        x11_connection: connected(),
        xwayland_server_marker: Probe::Connected(false),
        ..Default::default()
    };
    assert_eq!(classify_session(&snapshot), LinuxSession::Mixed);
}

#[test]
fn reports_environment_hints_against_live_session_probes() {
    let matching = LinuxRuntimeSnapshot {
        wayland_connection: connected(),
        x11_connection: connected(),
        xwayland_server_marker: Probe::Connected(true),
        desktop_hint: Desktop::Kde,
        compositor_probe: Probe::Connected(Desktop::Kde),
        environment_hints: [
            ("XDG_SESSION_TYPE".into(), "wayland".into()),
            ("XDG_CURRENT_DESKTOP".into(), "KDE".into()),
            ("WAYLAND_DISPLAY".into(), "wayland-1".into()),
            ("DISPLAY".into(), ":0".into()),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let diagnostics = session_environment_diagnostics(&matching);
    assert_eq!(diagnostics["XDG_SESSION_TYPE"], "matches_live_probe");
    assert_eq!(
        diagnostics["WAYLAND_DISPLAY_OR_SOCKET"],
        "matches_live_probe"
    );
    assert_eq!(diagnostics["DISPLAY"], "matches_live_probe");
    assert_eq!(diagnostics["XDG_CURRENT_DESKTOP"], "matches_live_probe");

    let inconsistent = LinuxRuntimeSnapshot {
        wayland_connection: Probe::Unavailable("socket missing".into()),
        x11_connection: connected(),
        xwayland_server_marker: Probe::Connected(false),
        environment_hints: [
            ("XDG_SESSION_TYPE".into(), "wayland".into()),
            ("WAYLAND_DISPLAY".into(), "wayland-1".into()),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let diagnostics = session_environment_diagnostics(&inconsistent);
    assert_eq!(diagnostics["XDG_SESSION_TYPE"], "mismatch_unreachable");
    assert_eq!(
        diagnostics["WAYLAND_DISPLAY_OR_SOCKET"],
        "mismatch_unreachable"
    );
}

#[test]
fn environment_hints_do_not_prove_a_session_or_xwayland() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: Probe::Advertised(()),
        x11_connection: Probe::Advertised(()),
        xwayland_server_marker: Probe::NotAttempted,
        desktop_hint: Desktop::Gnome,
        environment_hints: [("XDG_SESSION_TYPE".to_owned(), "wayland".to_owned())]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    assert_eq!(classify_session(&snapshot), LinuxSession::Unknown);
    let report = build_report(&snapshot, "x86_64");
    assert_eq!(
        report
            .records_for(ResourceKind::Session)
            .next()
            .unwrap()
            .evidence,
        EvidenceLevel::Unknown
    );
    assert_eq!(
        report
            .records_for(ResourceKind::Session)
            .next()
            .unwrap()
            .facts["desktop_hint"],
        "Gnome"
    );
    assert_eq!(
        report
            .records_for(ResourceKind::Session)
            .next()
            .unwrap()
            .facts["env_XDG_SESSION_TYPE"],
        "wayland"
    );
}

#[test]
fn advertised_wlroots_protocol_is_not_reported_as_a_probed_compositor() {
    let snapshot = LinuxRuntimeSnapshot {
        compositor_probe: Probe::Advertised(Desktop::Wlroots),
        wayland_protocols: vec!["zwlr_screencopy_manager_v1".to_owned()],
        ..Default::default()
    };
    let compositor = build_report(&snapshot, "x86_64")
        .records_for(ResourceKind::Compositor)
        .next()
        .unwrap()
        .clone();
    assert_eq!(compositor.evidence, EvidenceLevel::Advertised);
    assert_eq!(compositor.facts["family"], "Wlroots");
}

#[test]
fn unattempted_stream_does_not_appear_as_a_pipewire_or_audio_failure() {
    let snapshot = LinuxRuntimeSnapshot {
        pipewire_server: connected(),
        audio: AudioProbe {
            server: Probe::Advertised(AudioServer::PipeWireNative),
            input_stream: Probe::NotAttempted,
            output_stream: Probe::NotAttempted,
            system_audio_stream: Probe::NotAttempted,
            pulse_server_name: None,
            pulse_server_version: None,
            default_input_name: None,
            default_output_name: None,
            alsa_hardware_cards: Probe::NotAttempted,
            jack_server: Probe::NotAttempted,
        },
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let pipewire = report
        .records_for(ResourceKind::MediaServer)
        .next()
        .unwrap();
    let microphone = report.records_for(ResourceKind::Microphone).next().unwrap();
    assert_eq!(pipewire.evidence, EvidenceLevel::Probed);
    assert_eq!(pipewire.reason, None);
    assert_eq!(microphone.evidence, EvidenceLevel::Advertised);
    assert_eq!(microphone.reason, None);
}

#[test]
fn headless_requires_both_graphical_connections_to_be_unavailable() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: Probe::Unavailable("no compositor".into()),
        x11_connection: Probe::Unavailable("no X server".into()),
        ..Default::default()
    };
    assert_eq!(classify_session(&snapshot), LinuxSession::Headless);
    let report = build_report(&snapshot, "x86_64");
    assert_eq!(
        report
            .records_for(ResourceKind::Session)
            .next()
            .unwrap()
            .evidence,
        EvidenceLevel::Failed
    );
}

#[test]
fn a_failed_connection_probe_is_unknown_not_headless() {
    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection: Probe::Failed("socket error".into()),
        x11_connection: Probe::Unavailable("not configured".into()),
        ..Default::default()
    };
    assert_eq!(classify_session(&snapshot), LinuxSession::Unknown);
}

#[test]
fn portal_service_and_interface_are_advertised_before_consent() {
    let snapshot = LinuxRuntimeSnapshot {
        portal_service: connected(),
        portal_screencast_interface: Probe::Connected(5),
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let portal = record(&report, ResourceKind::ScreenCapture, "portal");
    assert_eq!(portal.evidence, EvidenceLevel::Advertised);
    assert_eq!(portal.facts["screencast_interface_version"], "5");
}

#[test]
fn portal_session_is_probed_but_not_active_until_a_frame_arrives() {
    let snapshot = LinuxRuntimeSnapshot {
        portal_screencast_interface: Probe::Connected(5),
        portal_capture: PortalCaptureOutcome::SessionCreated,
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    assert_eq!(
        record(&report, ResourceKind::ScreenCapture, "portal").evidence,
        EvidenceLevel::Probed
    );

    let active = LinuxRuntimeSnapshot {
        portal_capture: PortalCaptureOutcome::StreamStarted {
            pipewire_node_id: 1,
            first_frame_received: true,
        },
        ..snapshot
    };
    let report = build_report(&active, "x86_64");
    assert_eq!(
        record(&report, ResourceKind::ScreenCapture, "portal").evidence,
        EvidenceLevel::Active
    );
}

#[test]
fn portal_denial_cancel_missing_service_and_failure_are_distinguishable() {
    let denied = LinuxRuntimeSnapshot {
        portal_screencast_interface: Probe::Connected(5),
        portal_capture: PortalCaptureOutcome::PermissionDenied("permission denied".into()),
        ..Default::default()
    };
    let report = build_report(&denied, "x86_64");
    assert_eq!(
        record(&report, ResourceKind::ScreenCapture, "portal")
            .reason
            .as_deref(),
        Some("permission denied")
    );

    let cancelled = LinuxRuntimeSnapshot {
        portal_screencast_interface: Probe::Connected(5),
        portal_capture: PortalCaptureOutcome::Cancelled,
        ..Default::default()
    };
    let report = build_report(&cancelled, "x86_64");
    assert_eq!(
        record(&report, ResourceKind::ScreenCapture, "portal")
            .reason
            .as_deref(),
        Some("operation cancelled by the user")
    );

    let unavailable = LinuxRuntimeSnapshot {
        portal_service: Probe::Unavailable("service not installed".into()),
        ..Default::default()
    };
    assert_eq!(
        record(
            &build_report(&unavailable, "x86_64"),
            ResourceKind::ScreenCapture,
            "portal"
        )
        .evidence,
        EvidenceLevel::Failed
    );
}

#[test]
fn pipewire_connection_is_probed_and_nodes_keep_their_media_class() {
    let snapshot = LinuxRuntimeSnapshot {
        pipewire_server: connected(),
        pipewire_server_identity: Probe::Connected(PipeWireServerIdentity {
            name: "pipewire-0".into(),
            version: "1.6.12".into(),
        }),
        pipewire_nodes: vec![PipeWireNode {
            id: 10,
            media_class: "Video/Source".into(),
            name: "camera".into(),
            active: true,
        }],
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let pipewire = record(&report, ResourceKind::MediaServer, "pipewire");
    assert_eq!(pipewire.evidence, EvidenceLevel::Probed);
    assert_eq!(pipewire.facts["server_name"], "pipewire-0");
    assert_eq!(pipewire.facts["server_version"], "1.6.12");
    assert_eq!(pipewire.facts["node_10"], "Video/Source:camera:true");
}

#[test]
fn pipewire_video_source_is_advertised_without_claiming_capture_is_active() {
    let snapshot = LinuxRuntimeSnapshot {
        pipewire_server: connected(),
        pipewire_nodes: vec![PipeWireNode {
            id: 89,
            media_class: "Video/Source".into(),
            name: "virtual-camera".into(),
            active: true,
        }],
        ..Default::default()
    };
    let report = build_report(&snapshot, "aarch64");
    let source = report
        .records_for(ResourceKind::Camera)
        .find(|record| record.backend == "pipewire-video-source")
        .unwrap();
    assert_eq!(source.evidence, EvidenceLevel::Advertised);
    assert_eq!(source.facts["node_id"], "89");
    assert_eq!(source.facts["node_name"], "virtual-camera");
    assert_eq!(source.facts["stream_active"], "false");
}

#[test]
fn pulse_compatibility_is_not_mislabeled_as_native_pipewire() {
    let snapshot = LinuxRuntimeSnapshot {
        audio: AudioProbe {
            server: Probe::Connected(AudioServer::PipeWirePulse),
            input_stream: Probe::NotAttempted,
            output_stream: Probe::NotAttempted,
            system_audio_stream: Probe::NotAttempted,
            pulse_server_name: None,
            pulse_server_version: None,
            default_input_name: None,
            default_output_name: None,
            alsa_hardware_cards: Probe::NotAttempted,
            jack_server: Probe::NotAttempted,
        },
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    assert_eq!(
        report
            .records_for(ResourceKind::Microphone)
            .next()
            .unwrap()
            .backend,
        "pipewirepulse"
    );
    assert_eq!(
        report
            .records_for(ResourceKind::AudioPlayback)
            .next()
            .unwrap()
            .backend,
        "pipewirepulse"
    );
}

#[test]
fn input_and_output_streams_are_reported_separately() {
    let snapshot = LinuxRuntimeSnapshot {
        audio: AudioProbe {
            server: Probe::Connected(AudioServer::PipeWireNative),
            input_stream: Probe::Connected("mic0".into()),
            output_stream: Probe::Connected("sink0".into()),
            system_audio_stream: Probe::NotAttempted,
            pulse_server_name: None,
            pulse_server_version: None,
            default_input_name: None,
            default_output_name: None,
            alsa_hardware_cards: Probe::NotAttempted,
            jack_server: Probe::NotAttempted,
        },
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    assert_eq!(report.records_for(ResourceKind::Microphone).count(), 1);
    assert_eq!(report.records_for(ResourceKind::AudioPlayback).count(), 1);
}

#[test]
fn pipewire_sink_advertises_system_audio_without_starting_capture() {
    let snapshot = LinuxRuntimeSnapshot {
        pipewire_server: connected(),
        pipewire_nodes: vec![PipeWireNode {
            id: 62,
            media_class: "Audio/Sink".into(),
            name: "alsa_output.default".into(),
            active: true,
        }],
        ..Default::default()
    };
    let report = build_report(&snapshot, "aarch64");
    let system_audio = report
        .records_for(ResourceKind::SystemAudio)
        .next()
        .unwrap();
    assert_eq!(system_audio.backend, "pipewire-sink-monitor");
    assert_eq!(system_audio.evidence, EvidenceLevel::Advertised);
    assert_eq!(system_audio.facts["stream_probe"], "not_attempted");
    assert_eq!(
        system_audio.facts["monitor_capture"],
        "stream.capture.sink=true"
    );
    assert_eq!(system_audio.facts["explicit_sink_target_required"], "true");
    assert_eq!(system_audio.facts["sink_count"], "1");
    assert_eq!(system_audio.facts["sinks"], "62:alsa_output.default");
}

#[test]
fn started_pipewire_sink_monitor_is_reported_as_probed() {
    let snapshot = LinuxRuntimeSnapshot {
        pipewire_server: connected(),
        audio: AudioProbe {
            system_audio_stream: Probe::Connected("sink-62".into()),
            ..LinuxRuntimeSnapshot::default().audio
        },
        ..Default::default()
    };
    let report = build_report(&snapshot, "aarch64");
    let system_audio = report
        .records_for(ResourceKind::SystemAudio)
        .next()
        .unwrap()
        .clone();
    assert_eq!(system_audio.evidence, EvidenceLevel::Probed);
    assert_eq!(system_audio.reason, None);
    assert_eq!(system_audio.facts["active_target"], "sink-62");
}

#[test]
fn pipewire_without_sink_reports_system_audio_unavailable() {
    let snapshot = LinuxRuntimeSnapshot {
        pipewire_server: connected(),
        ..Default::default()
    };
    let report = build_report(&snapshot, "aarch64");
    let system_audio = report
        .records_for(ResourceKind::SystemAudio)
        .next()
        .unwrap();
    assert_eq!(system_audio.evidence, EvidenceLevel::Failed);
    assert_eq!(
        system_audio.reason.as_deref(),
        Some("PipeWire registry has no Audio/Sink node")
    );
}

#[test]
fn camera_open_and_stream_lifecycle_have_distinct_evidence() {
    let mut snapshot = LinuxRuntimeSnapshot {
        cameras: vec![CameraProbe {
            path: "/dev/video0".into(),
            label: Some("USB camera".into()),
            device_open: connected(),
            stream_started: false,
            single_planar_capture: true,
            multi_planar_capture: false,
            streaming_io: true,
            formats: vec!["NV12".into(), "YUYV".into()],
            formats_error: None,
        }],
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let camera = report.records_for(ResourceKind::Camera).next().unwrap();
    assert_eq!(camera.evidence, EvidenceLevel::Probed);
    assert_eq!(camera.facts["single_planar_capture"], "true");
    assert_eq!(camera.facts["multi_planar_capture"], "false");
    assert_eq!(camera.facts["streaming_io"], "true");
    snapshot.cameras[0].stream_started = true;
    assert_eq!(
        build_report(&snapshot, "x86_64")
            .records_for(ResourceKind::Camera)
            .next()
            .unwrap()
            .evidence,
        EvidenceLevel::Active
    );
}

#[test]
fn completed_empty_v4l2_inventory_is_distinct_from_a_failed_scan() {
    let no_camera = LinuxRuntimeSnapshot {
        camera_inventory: connected(),
        ..Default::default()
    };
    let camera = build_report(&no_camera, "x86_64")
        .records_for(ResourceKind::Camera)
        .next()
        .unwrap()
        .clone();
    assert_eq!(camera.evidence, EvidenceLevel::Probed);
    assert_eq!(
        camera.reason.as_deref(),
        Some("V4L2 inventory completed without finding a capture camera")
    );

    let denied = LinuxRuntimeSnapshot {
        camera_inventory: Probe::Denied("permission denied reading /dev".into()),
        ..Default::default()
    };
    let camera = build_report(&denied, "x86_64")
        .records_for(ResourceKind::Camera)
        .next()
        .unwrap()
        .clone();
    assert_eq!(camera.evidence, EvidenceLevel::Failed);
    assert_eq!(
        camera.reason.as_deref(),
        Some("permission denied reading /dev")
    );
}

#[test]
fn an_unattempted_v4l2_inventory_remains_unknown() {
    let camera = build_report(&LinuxRuntimeSnapshot::default(), "x86_64")
        .records_for(ResourceKind::Camera)
        .next()
        .unwrap()
        .clone();
    assert_eq!(camera.evidence, EvidenceLevel::Unknown);
    assert_eq!(
        camera.reason.as_deref(),
        Some("V4L2 camera inventory was not attempted")
    );
}

#[test]
fn camera_permission_and_busy_errors_retain_their_reason() {
    for reason in ["permission denied", "device busy"] {
        let snapshot = LinuxRuntimeSnapshot {
            cameras: vec![CameraProbe {
                path: "/dev/video0".into(),
                label: None,
                device_open: Probe::Failed(reason.into()),
                stream_started: false,
                single_planar_capture: false,
                multi_planar_capture: false,
                streaming_io: false,
                formats: vec![],
                formats_error: None,
            }],
            ..Default::default()
        };
        let report = build_report(&snapshot, "x86_64");
        let camera = report.records_for(ResourceKind::Camera).next().unwrap();
        assert_eq!(camera.evidence, EvidenceLevel::Failed);
        assert_eq!(camera.reason.as_deref(), Some(reason));
    }
}

#[test]
fn gpu_vendor_name_does_not_prove_pipeline_activation() {
    let snapshot = LinuxRuntimeSnapshot {
        gpus: vec![GpuProbe {
            vendor: "NVIDIA".into(),
            device: "GPU 0".into(),
            device_type: "discrete".into(),
            driver_version_raw: Some(0x1234_abcd),
            api_version: Some("1.3.0".into()),
            vulkan_loader: connected(),
            physical_device: connected(),
            vulkan_device_extensions: Probe::Connected(Vec::new()),
            logical_device_created: false,
            logical_device_creation: Probe::NotAttempted,
            vaapi: vec![],
            nvenc: vec![],
            nvdec: vec![],
            active_in_pipeline: false,
        }],
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    let gpu = report.records_for(ResourceKind::Gpu).next().unwrap();
    assert_eq!(gpu.evidence, EvidenceLevel::Probed);
    assert_eq!(gpu.facts["driver_version_raw"], "0x1234abcd");
    assert_eq!(gpu.facts["api_version"], "1.3.0");
}

#[test]
fn vulkan_instance_failure_is_reported_as_failed_with_its_actual_reason() {
    let snapshot = LinuxRuntimeSnapshot {
        gpus: vec![GpuProbe {
            vendor: "Unknown".into(),
            device: "No usable Vulkan physical device".into(),
            device_type: "unknown".into(),
            driver_version_raw: None,
            api_version: None,
            vulkan_loader: connected(),
            physical_device: Probe::Failed("Vulkan instance creation failed".into()),
            vulkan_device_extensions: Probe::NotAttempted,
            logical_device_created: false,
            logical_device_creation: Probe::NotAttempted,
            vaapi: vec![],
            nvenc: vec![],
            nvdec: vec![],
            active_in_pipeline: false,
        }],
        ..Default::default()
    };

    let report = build_report(&snapshot, "x86_64");
    let gpu = report.records_for(ResourceKind::Gpu).next().unwrap();
    assert_eq!(gpu.evidence, EvidenceLevel::Failed);
    assert_eq!(
        gpu.reason.as_deref(),
        Some("Vulkan instance creation failed")
    );
}

#[test]
fn hardware_codec_moves_from_advertised_to_probed_to_active() {
    let mut snapshot = LinuxRuntimeSnapshot {
        gpus: vec![GpuProbe {
            vendor: "AMD".into(),
            device: "GPU 0".into(),
            device_type: "integrated".into(),
            driver_version_raw: None,
            api_version: None,
            vulkan_loader: connected(),
            physical_device: connected(),
            vulkan_device_extensions: Probe::Connected(Vec::new()),
            logical_device_created: true,
            logical_device_creation: Probe::Connected(()),
            vaapi: vec![CodecProbe {
                name: "h264".into(),
                advertised: true,
                session_created: false,
                active_in_pipeline: false,
                detail: None,
            }],
            nvenc: vec![],
            nvdec: vec![CodecProbe {
                name: "h264".into(),
                advertised: true,
                session_created: true,
                active_in_pipeline: false,
                detail: None,
            }],
            active_in_pipeline: false,
        }],
        ..Default::default()
    };
    let report = build_report(&snapshot, "x86_64");
    assert_eq!(
        report
            .records_for(ResourceKind::VideoEncoder)
            .next()
            .unwrap()
            .evidence,
        EvidenceLevel::Advertised
    );
    assert_eq!(
        report
            .records_for(ResourceKind::VideoDecoder)
            .next()
            .unwrap()
            .evidence,
        EvidenceLevel::Probed
    );
    snapshot.gpus[0].nvdec[0].active_in_pipeline = true;
    let report = build_report(&snapshot, "x86_64");
    assert_eq!(
        report
            .records_for(ResourceKind::VideoDecoder)
            .next()
            .unwrap()
            .evidence,
        EvidenceLevel::Active
    );
}

#[test]
fn dmabuf_proof_requires_export_import_and_synchronization() {
    for exported in [false, true] {
        for imported in [false, true] {
            for synchronized in [false, true] {
                for active in [false, true] {
                    let snapshot = LinuxRuntimeSnapshot {
                        dmabuf: vec![DmaBufProbe {
                            format: "NV12".into(),
                            modifier: 0x0100_0000_0000_0001,
                            producer_exported: exported,
                            consumer_imported: imported,
                            synchronization_verified: synchronized,
                            active_in_pipeline: active,
                        }],
                        ..Default::default()
                    };
                    let evidence = record(
                        &build_report(&snapshot, "x86_64"),
                        ResourceKind::SharedFrame,
                        "dma-buf",
                    )
                    .evidence;
                    let complete = exported && imported && synchronized;
                    let expected = if complete && active {
                        EvidenceLevel::Active
                    } else if complete {
                        EvidenceLevel::Probed
                    } else if exported {
                        EvidenceLevel::Advertised
                    } else {
                        EvidenceLevel::Failed
                    };
                    assert_eq!(evidence, expected);
                }
            }
        }
    }
}
