//! CoreAudio device inventory, capture and playback for the macOS adapter.
//!
//! Enumeration reads HAL properties and the existing TCC microphone status. It
//! does not open an Audio Unit, start an IOProc, or request microphone access.

mod capture;
mod playback;

pub use capture::{
    MacAudioBlock, MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureConfigError,
    MacAudioCaptureError, MacAudioCaptureMetrics,
};
pub use playback::{
    MacAudioPlayback, MacAudioPlaybackBuffer, MacAudioPlaybackBufferUnavailable,
    MacAudioPlaybackConfig, MacAudioPlaybackConfigError, MacAudioPlaybackError,
    MacAudioPlaybackMetrics, MacAudioPlaybackSubmitError,
};

use coreaudio::audio_unit::{Scope, macos_helpers};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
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
    // SAFETY: AVMediaTypeAudio is an immutable AVFoundation media type. This
    // reads TCC state only and never requests permission or opens a stream.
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
