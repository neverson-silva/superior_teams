//! Linux camera permission requests through the XDG Camera portal.

use std::{
    io,
    os::fd::OwnedFd,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

use ashpd::{
    Error as PortalError,
    desktop::{ResponseError, camera::Camera},
};

const CAMERA_PERMISSION_TIMEOUT: Duration = Duration::from_secs(120);

/// One-use PipeWire remote returned after XDG Camera portal consent.
///
/// The remote is scoped by the desktop's camera permission policy. Camera
/// frames captured with this grant must connect to this FD, not the caller's
/// unrestricted PipeWire socket.
#[derive(Debug)]
pub struct LinuxCameraAccessGrant {
    remote: OwnedFd,
}

impl LinuxCameraAccessGrant {
    pub fn into_pipewire_remote(self) -> OwnedFd {
        self.remote
    }
}

/// Result of a user-mediated XDG Camera portal request.
#[derive(Debug)]
pub enum LinuxCameraPermissionOutcome {
    Granted(LinuxCameraAccessGrant),
    DeniedOrCancelled(String),
    Failed(String),
}

/// Linux has no app-facing microphone consent portal. PipeWire/WirePlumber
/// evaluates host or sandbox policy when the caller starts its input stream;
/// this value is informational and is not an authorization grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinuxMicrophonePermissionDecision {
    EnforcedWhenPipeWireStreamStarts,
}

/// Starts the explicit Camera portal request off the caller's UI thread.
pub fn request_camera_access() -> io::Result<Receiver<LinuxCameraPermissionOutcome>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("superiorteams-camera-permission".to_owned())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(request_camera_access_inner()),
                Err(error) => LinuxCameraPermissionOutcome::Failed(format!(
                    "could not create Camera portal runtime: {error}"
                )),
            };
            let _ = sender.send(outcome);
        })?;
    Ok(receiver)
}

async fn request_camera_access_inner() -> LinuxCameraPermissionOutcome {
    let camera = match tokio::time::timeout(CAMERA_PERMISSION_TIMEOUT, Camera::new()).await {
        Ok(Ok(camera)) => camera,
        Ok(Err(error)) => {
            return LinuxCameraPermissionOutcome::Failed(format!(
                "XDG Camera portal is unavailable: {error}"
            ));
        }
        Err(_) => {
            return LinuxCameraPermissionOutcome::Failed(
                "timed out connecting to the XDG Camera portal".into(),
            );
        }
    };

    match tokio::time::timeout(CAMERA_PERMISSION_TIMEOUT, camera.is_present()).await {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => {
            return LinuxCameraPermissionOutcome::Failed(
                "XDG Camera portal reports no camera devices".into(),
            );
        }
        Ok(Err(error)) => {
            return LinuxCameraPermissionOutcome::Failed(format!(
                "could not query XDG Camera portal devices: {error}"
            ));
        }
        Err(_) => {
            return LinuxCameraPermissionOutcome::Failed(
                "timed out querying XDG Camera portal devices".into(),
            );
        }
    }

    let request = match tokio::time::timeout(
        CAMERA_PERMISSION_TIMEOUT,
        camera.request_access(Default::default()),
    )
    .await
    {
        Ok(Ok(request)) => request,
        Ok(Err(error)) => {
            return map_camera_portal_error("XDG Camera access request failed", error);
        }
        Err(_) => {
            return LinuxCameraPermissionOutcome::Failed(
                "timed out waiting for XDG Camera permission".into(),
            );
        }
    };

    if let Err(error) = request.response() {
        return map_camera_portal_error("XDG Camera permission response failed", error);
    }

    match tokio::time::timeout(
        CAMERA_PERMISSION_TIMEOUT,
        camera.open_pipe_wire_remote(Default::default()),
    )
    .await
    {
        Ok(Ok(remote)) => LinuxCameraPermissionOutcome::Granted(LinuxCameraAccessGrant { remote }),
        Ok(Err(error)) => LinuxCameraPermissionOutcome::Failed(format!(
            "camera permission was granted but PipeWire remote creation failed: {error}"
        )),
        Err(_) => LinuxCameraPermissionOutcome::Failed(
            "timed out opening the camera-scoped PipeWire remote".into(),
        ),
    }
}

fn map_camera_portal_error(context: &str, error: PortalError) -> LinuxCameraPermissionOutcome {
    let message = format!("{context}: {error}");
    if matches!(error, PortalError::Response(ResponseError::Cancelled)) {
        LinuxCameraPermissionOutcome::DeniedOrCancelled(message)
    } else {
        LinuxCameraPermissionOutcome::Failed(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_portal_cancel_is_not_reported_as_a_grant_or_transport_failure() {
        let outcome = map_camera_portal_error(
            "XDG Camera access request failed",
            PortalError::Response(ResponseError::Cancelled),
        );
        assert!(matches!(
            outcome,
            LinuxCameraPermissionOutcome::DeniedOrCancelled(reason)
                if reason.to_ascii_lowercase().contains("cancelled")
        ));
    }

    #[test]
    fn camera_portal_transport_errors_remain_failures() {
        let outcome = map_camera_portal_error(
            "XDG Camera access request failed",
            PortalError::Response(ResponseError::Other),
        );
        assert!(matches!(
            outcome,
            LinuxCameraPermissionOutcome::Failed(reason)
                if reason.contains("Portal request didn't succeed")
        ));
    }
}
