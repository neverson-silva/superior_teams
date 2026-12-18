//! CoreAudio device inventory, capture and playback for the macOS adapter.
//!
//! Enumeration reads HAL properties and the existing TCC microphone status. It
//! does not open an Audio Unit, start an IOProc, or request microphone access.
//! Permission requests are explicit through [`request_microphone_access`].

mod capture;
mod playback;
mod system_capture;

pub use capture::{
    MacAudioBlock, MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureConfigError,
    MacAudioCaptureError, MacAudioCaptureMetrics,
};
pub use playback::{
    MacAudioPlayback, MacAudioPlaybackBuffer, MacAudioPlaybackBufferUnavailable,
    MacAudioPlaybackConfig, MacAudioPlaybackConfigError, MacAudioPlaybackError,
    MacAudioPlaybackMetrics, MacAudioPlaybackSubmitError,
};
pub use system_capture::{MacSystemAudioCapture, MacSystemAudioCaptureError};

use block2::RcBlock;
use coreaudio::audio_unit::{Scope, macos_helpers};
use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_avf_audio::{AVAudioApplication, AVAudioApplicationRecordPermission};
use objc2_foundation::NSProcessInfo;
use std::sync::mpsc::{self, Receiver};
use superiorteams_media_core::capability::{CapabilityRecord, EvidenceLevel, ResourceKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacAudioDirection {
    Input,
    Output,
}

impl MacAudioDirection {
    fn scope(self) -> Scope {
        match self {
            Self::Input => Scope::Input,
            Self::Output => Scope::Output,
        }
    }

    fn resource(self) -> ResourceKind {
        match self {
            Self::Input => ResourceKind::Microphone,
            Self::Output => ResourceKind::AudioPlayback,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
        }
    }
}

/// A CoreAudio endpoint observed in the current HAL inventory.
///
/// `device_id` is a runtime AudioObjectID, not a persistent device identity;
/// callers must rediscover devices after topology changes and must not persist
/// this value across sessions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacAudioDevice {
    pub device_id: u32,
    pub name: String,
    pub direction: MacAudioDirection,
    pub is_default: bool,
}

/// Enumerate CoreAudio input and output endpoints without opening a stream.
///
/// A metadata failure is preserved as an error instead of silently returning a
/// partial list. The caller can retry after a device topology change.
pub fn discover_audio_devices() -> Result<Vec<MacAudioDevice>, String> {
    let mut devices = Vec::new();
    for direction in [MacAudioDirection::Input, MacAudioDirection::Output] {
        devices.extend(discover_direction(direction)?.0);
    }
    Ok(devices)
}

/// Request microphone access without blocking the calling thread.
///
/// The receiver resolves immediately for an existing TCC decision or when
/// macOS completes its permission prompt. Callers must wait for the response
/// before starting microphone capture.
pub fn request_microphone_access() -> Result<Receiver<bool>, MacAudioCaptureError> {
    let (sender, receiver) = mpsc::sync_channel(1);

    #[cfg(feature = "test-fault-injection")]
    if matches!(
        injected_microphone_authorization(),
        Some("denied" | "restricted")
    ) {
        let _ = sender.send(false);
        return Ok(receiver);
    }

    let os_version = NSProcessInfo::processInfo().operatingSystemVersion();
    if os_version.majorVersion >= 14 {
        // SAFETY: AVAudioApplication is available from macOS 14; the runtime
        // version check keeps older systems on the AVFoundation fallback.
        let permission = unsafe { AVAudioApplication::sharedInstance().recordPermission() };
        match permission {
            AVAudioApplicationRecordPermission::Granted => {
                let _ = sender.send(true);
            }
            AVAudioApplicationRecordPermission::Denied => {
                let _ = sender.send(false);
            }
            AVAudioApplicationRecordPermission::Undetermined => {
                let completion = RcBlock::new(move |granted: Bool| {
                    let _ = sender.send(granted.as_bool());
                });
                // SAFETY: AVAudioApplication retains the completion block and
                // invokes it when the user resolves the microphone prompt.
                unsafe {
                    AVAudioApplication::requestRecordPermissionWithCompletionHandler(&completion)
                };
            }
            _ => {
                let _ = sender.send(false);
            }
        }
    } else {
        // SAFETY: AVMediaTypeAudio is an immutable AVFoundation media type.
        let Some(media_type) = (unsafe { AVMediaTypeAudio }) else {
            return Err(MacAudioCaptureError::MicrophonePermissionRequest(
                "AVMediaTypeAudio constant is unavailable",
            ));
        };
        // SAFETY: This reads TCC state and does not open an audio stream.
        let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(media_type) };
        match status {
            AVAuthorizationStatus::Authorized => {
                let _ = sender.send(true);
            }
            AVAuthorizationStatus::Denied | AVAuthorizationStatus::Restricted => {
                let _ = sender.send(false);
            }
            AVAuthorizationStatus::NotDetermined => {
                let completion = RcBlock::new(move |granted: Bool| {
                    let _ = sender.send(granted.as_bool());
                });
                // SAFETY: The block sends the result over a thread-safe channel;
                // AVFoundation invokes it on an arbitrary dispatch queue.
                unsafe {
                    AVCaptureDevice::requestAccessForMediaType_completionHandler(
                        media_type,
                        &completion,
                    )
                };
            }
            _ => {
                let _ = sender.send(false);
            }
        }
    }
    Ok(receiver)
}

pub(super) fn audio_inventory_report() -> Vec<CapabilityRecord> {
    let mut records = Vec::new();
    for direction in [MacAudioDirection::Input, MacAudioDirection::Output] {
        match discover_direction(direction) {
            Ok((devices, default_id)) => {
                let resource = direction.resource();
                let count = devices.len();
                let mut summary = CapabilityRecord::new(
                    resource,
                    "core-audio",
                    EvidenceLevel::Probed,
                    if count == 0 {
                        Some(format!(
                            "CoreAudio enumerated no {} devices",
                            direction.label()
                        ))
                    } else {
                        None
                    },
                )
                .with_fact("direction", direction.label())
                .with_fact("device_count", count.to_string())
                .with_fact(
                    "default_device_id",
                    default_id.map_or_else(|| "none".into(), |id| id.to_string()),
                )
                .with_fact("stream_started", "false")
                .with_fact("permission_requested", "false");

                if direction == MacAudioDirection::Input {
                    summary = summary.with_fact("authorization", microphone_authorization_label());
                }
                records.push(summary);

                for device in devices {
                    records.push(
                        CapabilityRecord::new(
                            resource,
                            "core-audio",
                            EvidenceLevel::Probed,
                            None::<String>,
                        )
                        .with_fact("device_id", device.device_id.to_string())
                        .with_fact("name", device.name)
                        .with_fact("direction", direction.label())
                        .with_fact("is_default", device.is_default.to_string())
                        .with_fact("stream_started", "false")
                        .with_fact("permission_requested", "false"),
                    );
                }
            }
            Err(error) => {
                let mut failure = CapabilityRecord::new(
                    direction.resource(),
                    "core-audio",
                    EvidenceLevel::Failed,
                    Some(error),
                )
                .with_fact("direction", direction.label())
                .with_fact("device_count", "unknown")
                .with_fact("stream_started", "false")
                .with_fact("permission_requested", "false");
                if direction == MacAudioDirection::Input {
                    failure = failure.with_fact("authorization", microphone_authorization_label());
                }
                records.push(failure);
            }
        }
    }
    records
}

fn discover_direction(
    direction: MacAudioDirection,
) -> Result<(Vec<MacAudioDevice>, Option<u32>), String> {
    let ids =
        macos_helpers::get_audio_device_ids_for_scope(direction.scope()).map_err(|error| {
            format!(
                "CoreAudio {} device enumeration failed: {error}",
                direction.label()
            )
        })?;
    let default_id = macos_helpers::get_default_device_id(direction == MacAudioDirection::Input);
    let mut devices = Vec::with_capacity(ids.len());

    for device_id in ids {
        match macos_helpers::get_audio_device_supports_scope(device_id, direction.scope()) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => {
                return Err(format!(
                    "CoreAudio {} capability query failed for device {device_id}: {error}",
                    direction.label()
                ));
            }
        }
        let name = macos_helpers::get_device_name(device_id).map_err(|error| {
            format!(
                "CoreAudio {} name query failed for device {device_id}: {error}",
                direction.label()
            )
        })?;
        devices.push(MacAudioDevice {
            device_id,
            name,
            direction,
            is_default: default_id == Some(device_id),
        });
    }
    Ok((devices, default_id))
}

fn microphone_authorization_label() -> &'static str {
    #[cfg(feature = "test-fault-injection")]
    if let Some(status) = injected_microphone_authorization() {
        return status;
    }

    let os_version = NSProcessInfo::processInfo().operatingSystemVersion();
    if os_version.majorVersion >= 14 {
        // SAFETY: AVAudioApplication is available from macOS 14; querying its
        // record permission reads TCC state without opening a stream or prompt.
        return match unsafe { AVAudioApplication::sharedInstance().recordPermission() } {
            AVAudioApplicationRecordPermission::Undetermined => "not_determined",
            AVAudioApplicationRecordPermission::Denied => "denied",
            AVAudioApplicationRecordPermission::Granted => "authorized",
            _ => "unknown",
        };
    }

    // SAFETY: AVMediaTypeAudio is an immutable AVFoundation media type. This
    // legacy query reads TCC state only and never requests permission/opens a stream.
    let Some(media_type) = (unsafe { AVMediaTypeAudio }) else {
        return "unknown";
    };
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(media_type) };
    match status {
        AVAuthorizationStatus::NotDetermined => "not_determined",
        AVAuthorizationStatus::Restricted => "restricted",
        AVAuthorizationStatus::Denied => "denied",
        AVAuthorizationStatus::Authorized => "authorized",
        _ => "unknown",
    }
}

#[cfg(feature = "test-fault-injection")]
fn injected_microphone_authorization() -> Option<&'static str> {
    match std::env::var("SUPERIORTEAMS_TEST_MACOS_MICROPHONE_AUTHORIZATION")
        .ok()?
        .as_str()
    {
        "not_determined" => Some("not_determined"),
        "restricted" => Some("restricted"),
        "denied" => Some("denied"),
        "authorized" => Some("authorized"),
        _ => None,
    }
}
