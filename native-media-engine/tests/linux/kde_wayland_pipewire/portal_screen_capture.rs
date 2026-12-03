#![cfg(target_os = "linux")]

use std::time::Duration;

use superiorteams_media_core::capability::{EvidenceLevel, ResourceKind};
use superiorteams_media_core::frame::NativeResourceKind;
use superiorteams_media_platform::linux_model::{
    LinuxRuntimeSnapshot, PortalCaptureFailureStage, PortalCaptureOutcome, Probe, build_report,
};
use superiorteams_media_platform::{
    LinuxPortalNativeVideoFrame, LinuxVulkanDmaBufImage, capture_portal_screencast,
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
#[ignore = "requires PipeWire restart during active screen capture and a new Portal consent selection"]
fn active_portal_capture_requests_a_new_session_after_pipewire_restart() {
    let result = capture_portal_screencast(Duration::from_secs(20))
        .expect("select a source again after PipeWire restarts");
    assert_eq!(result.metrics.recovery_attempts, 1);
    assert!(result.metrics.frames_received > 0);
    assert!(!result.frames.is_empty());
}
