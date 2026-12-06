use objc2::rc::Retained;
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVCaptureDeviceDiscoverySession,
    AVCaptureDevicePosition, AVCaptureDeviceType, AVCaptureDeviceTypeBuiltInWideAngleCamera,
    AVCaptureDeviceTypeExternal, AVMediaTypeVideo,
};
use objc2_foundation::NSArray;
use superiorteams_media_core::capability::{
    CapabilityRecord, CapabilityReport, EvidenceLevel, ResourceKind,
};

/// Collect non-interactive Metal device inventory from the current Mac.
/// Listing devices does not create a command queue, submit work, or start a
/// media pipeline.
pub(super) fn collect_host_report() -> CapabilityReport {
    let mut report = CapabilityReport::new("macos", std::env::consts::ARCH);
    let devices = metal::Device::all();

    if devices.is_empty() {
        report.push(CapabilityRecord::new(
            ResourceKind::Gpu,
            "metal",
            EvidenceLevel::Unknown,
            Some("Metal returned no available devices"),
        ));
    }

    for (index, device) in devices.iter().enumerate() {
        report.push(
            CapabilityRecord::new(
                ResourceKind::Gpu,
                "metal",
                EvidenceLevel::Probed,
                None::<String>,
            )
            .with_fact("index", index.to_string())
            .with_fact("name", device.name().to_owned())
            .with_fact("registry_id", device.registry_id().to_string())
            .with_fact("low_power", device.is_low_power().to_string())
            .with_fact("unified_memory", device.has_unified_memory().to_string())
            .with_fact("headless", device.is_headless().to_string())
            .with_fact("removable", device.is_removable().to_string()),
        );
    }

    for record in camera_inventory() {
        report.push(record);
    }

    for record in audio::audio_inventory_report() {
        report.push(record);
    }
    for record in screen_capture::screen_capture_inventory_report() {
        report.push(record);
    }

    for (resource, backend, detail) in [
        (
            ResourceKind::SystemAudio,
            "core-audio",
            "CoreAudio process-tap capture is implemented for macOS 14.2+; passive inventory does not create a tap or request system-audio permission",
        ),
        (
            ResourceKind::VideoEncoder,
            "video-toolbox",
            "no encoder session is allocated during passive inventory; create a VideoToolbox session for an explicit codec probe",
        ),
        (
            ResourceKind::VideoDecoder,
            "video-toolbox",
            "no decoder session is allocated during passive inventory; create a VideoToolbox session for an explicit codec probe",
        ),
        (
            ResourceKind::SharedFrame,
            "iosurface-metal",
            "shared-frame import/export probe is not implemented yet",
        ),
        (
            ResourceKind::Compositor,
            "metal-renderer",
            "Metal composition accepts imported NV12, P010, and YUYV frames and writes physical-pixel tiles into one bounded BGRA texture; passive inventory does not allocate pipelines or start composition",
        ),
    ] {
        report.push(CapabilityRecord::new(
            resource,
            backend,
            EvidenceLevel::Unknown,
            Some(detail),
        ));
    }
    report
}

mod audio;
mod callback_timing;
mod camera;
mod clock;
mod core_video;
mod metal_import;
mod metal_process;
mod render;
mod screen_capture;
mod usb;
mod video_output_pool;
mod video_toolbox;
mod video_toolbox_decoder;

pub use clock::MacTimestampClockDomain;

pub use audio::{
    MacAudioBlock, MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureConfigError,
    MacAudioCaptureError, MacAudioCaptureMetrics, MacAudioDevice, MacAudioDirection,
    MacAudioPlayback, MacAudioPlaybackBuffer, MacAudioPlaybackBufferUnavailable,
    MacAudioPlaybackConfig, MacAudioPlaybackConfigError, MacAudioPlaybackError,
    MacAudioPlaybackMetrics, MacAudioPlaybackSubmitError, MacSystemAudioCapture,
    MacSystemAudioCaptureError, discover_audio_devices, request_microphone_access,
};
pub use camera::{
    MacCameraCapture, MacCameraCaptureError, MacCameraCaptureMetrics, MacCameraDeviceInfo,
    MacCameraFormatInfo, MacCameraFormatRequest, MacCameraFrameRateRange, discover_cameras,
    request_camera_access,
};
pub use core_video::{
    MacCoreVideoFrameError, MacCoreVideoPixelBuffer, wrap_core_video_pixel_buffer,
};
pub use metal_import::{
    ImportedMetalFrame, ImportedMetalPixelFormat, ImportedMetalPlane, MacMetalFrameImportError,
    MacMetalFrameImporter,
};
pub use metal_process::{
    MacMetalCompositionDiagnosticReport, MacMetalCompositionMetrics, MacMetalCompositionRect,
    MacMetalCompositionSubmission, MacMetalCompositionTile, MacMetalDiagnosticReport,
    MacMetalGpuTiming, MacMetalOutputStorage, MacMetalOutputTexture,
    MacMetalPresentationSubmission, MacMetalResizeDiagnosticReport, MacMetalVideoMetrics,
    MacMetalVideoProcessError, MacMetalVideoProcessor, MacMetalVideoSubmission,
    MacMetalYuvConversion, MacMetalYuvConversionResolution, MacMetalYuvMatrix, MacMetalYuvRange,
};
pub use render::{MacMetalDrawable, MacMetalLayerPresenter, MacMetalRenderError};
pub use screen_capture::{
    MacScreenApplication, MacScreenCapture, MacScreenCaptureConfig, MacScreenCaptureConfigError,
    MacScreenCaptureDynamicRange, MacScreenCaptureError, MacScreenCaptureMetrics,
    MacScreenCapturePicker, MacScreenCaptureTarget, MacScreenDisplay, MacScreenWindow,
    discover_screen_displays, discover_screen_windows, request_screen_capture_access,
    screen_capture_access_granted, screen_capture_hdr_is_supported,
    screen_content_picker_is_supported,
};
pub use video_output_pool::{MacCoreVideoOutputPool, MacCoreVideoOutputPoolError};
pub use video_toolbox::{MacVideoEncoder, MacVideoEncoderError, MacVideoEncoderMetrics};
pub use video_toolbox_decoder::{
    MacVideoDecoder, MacVideoDecoderError, MacVideoDecoderMetrics, MacVideoDecoderOutputPixelFormat,
};

/// Enumerate currently available camera devices and read the app's existing
/// authorization state. This does not request authorization or create an
/// AVCaptureSession/AVCaptureDeviceInput.
fn camera_inventory() -> Vec<CapabilityRecord> {
    let authorization = match camera_authorization_status() {
        Ok(status) => authorization_label(status),
        Err(error) => {
            return vec![CapabilityRecord::new(
                ResourceKind::Camera,
                "avfoundation",
                EvidenceLevel::Failed,
                Some(error),
            )];
        }
    };
    let devices = match discover_camera_devices() {
        Ok(devices) => devices,
        Err(error) => {
            return vec![CapabilityRecord::new(
                ResourceKind::Camera,
                "avfoundation",
                EvidenceLevel::Failed,
                Some(error),
            )];
        }
    };
    let device_count = devices.len();

    let mut records = Vec::with_capacity(device_count.max(1));
    records.push(
        CapabilityRecord::new(
            ResourceKind::Camera,
            "avfoundation",
            EvidenceLevel::Probed,
            if device_count == 0 {
                Some("AVFoundation discovery returned no available camera devices")
            } else {
                None
            },
        )
        .with_fact("device_count", device_count.to_string())
        .with_fact("authorization", authorization)
        .with_fact("capture_started", "false")
        .with_fact("permission_requested", "false"),
    );

    for (index, device) in devices.iter().enumerate() {
        // SAFETY: These getters read metadata from devices owned by the
        // discovery session and do not start capture or change configuration.
        let (name, unique_id, manufacturer, connected, in_use, suspended, external, position) = unsafe {
            (
                device.localizedName().to_string(),
                device.uniqueID().to_string(),
                device.manufacturer().to_string(),
                device.isConnected(),
                device.isInUseByAnotherApplication(),
                device.isSuspended(),
                device.deviceType().to_string() == AVCaptureDeviceTypeExternal.to_string(),
                device.position().0,
            )
        };
        let formats = camera::describe_camera_formats(device);
        let mut record = CapabilityRecord::new(
            ResourceKind::Camera,
            "avfoundation",
            EvidenceLevel::Probed,
            None::<String>,
        )
        .with_fact("index", index.to_string())
        .with_fact("name", name)
        .with_fact("unique_id", unique_id)
        .with_fact("manufacturer", manufacturer)
        .with_fact("connected", connected.to_string())
        .with_fact("in_use_by_another_application", in_use.to_string())
        .with_fact("suspended", suspended.to_string())
        .with_fact("external", external.to_string())
        .with_fact("position", position.to_string())
        .with_fact("supported_format_count", formats.len().to_string())
        .with_fact("authorization", authorization)
        .with_fact("capture_started", "false")
        .with_fact("permission_requested", "false");
        for format in formats {
            let format_key = format.format_index;
            let frame_rate_ranges = format
                .frame_rate_ranges
                .iter()
                .map(|range| format!("{}-{}", range.minimum_fps, range.maximum_fps))
                .collect::<Vec<_>>()
                .join(",");
            record = record
                .with_fact(
                    format!("format.{format_key}.width"),
                    format.width.to_string(),
                )
                .with_fact(
                    format!("format.{format_key}.height"),
                    format.height.to_string(),
                )
                .with_fact(
                    format!("format.{format_key}.media_subtype"),
                    format.media_subtype.to_string(),
                )
                .with_fact(
                    format!("format.{format_key}.pixel_format_fourcc"),
                    format.pixel_format_fourcc,
                )
                .with_fact(
                    format!("format.{format_key}.frame_rate_ranges_fps"),
                    frame_rate_ranges,
                );
        }
        records.push(record);
    }
    records
}

pub(super) fn discover_camera_devices() -> Result<Vec<Retained<AVCaptureDevice>>, String> {
    // SAFETY: AVMediaTypeVideo is an immutable AVFoundation constant.
    let Some(media_type) = (unsafe { AVMediaTypeVideo }) else {
        return Err("AVMediaTypeVideo constant is unavailable".into());
    };
    // SAFETY: These are immutable AVFoundation constants.
    let device_types: [&AVCaptureDeviceType; 2] = unsafe {
        [
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            AVCaptureDeviceTypeExternal,
        ]
    };
    let device_types = NSArray::from_slice(&device_types);
    // SAFETY: The inputs are valid constants and discovery does not open a
    // capture device or change its configuration.
    let discovery = unsafe {
        AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
            &device_types,
            Some(media_type),
            AVCaptureDevicePosition::Unspecified,
        )
    };
    // SAFETY: Reading the devices property is a read-only inventory operation.
    Ok(unsafe { discovery.devices() }.to_vec())
}

pub(super) fn camera_authorization_status() -> Result<AVAuthorizationStatus, String> {
    #[cfg(feature = "test-fault-injection")]
    if let Some(status) = injected_camera_authorization_status() {
        return Ok(status);
    }

    // SAFETY: AVMediaTypeVideo is an immutable AVFoundation constant.
    let Some(media_type) = (unsafe { AVMediaTypeVideo }) else {
        return Err("AVMediaTypeVideo constant is unavailable".into());
    };
    // SAFETY: This reads the existing authorization status without requesting access.
    Ok(unsafe { AVCaptureDevice::authorizationStatusForMediaType(media_type) })
}

#[cfg(feature = "test-fault-injection")]
fn injected_camera_authorization_status() -> Option<AVAuthorizationStatus> {
    match std::env::var("SUPERIORTEAMS_TEST_MACOS_CAMERA_AUTHORIZATION")
        .ok()?
        .as_str()
    {
        "not_determined" => Some(AVAuthorizationStatus::NotDetermined),
        "restricted" => Some(AVAuthorizationStatus::Restricted),
        "denied" => Some(AVAuthorizationStatus::Denied),
        "authorized" => Some(AVAuthorizationStatus::Authorized),
        _ => None,
    }
}

fn authorization_label(status: AVAuthorizationStatus) -> &'static str {
    match status {
        AVAuthorizationStatus::NotDetermined => "not_determined",
        AVAuthorizationStatus::Restricted => "restricted",
        AVAuthorizationStatus::Denied => "denied",
        AVAuthorizationStatus::Authorized => "authorized",
        _ => "unknown",
    }
}
