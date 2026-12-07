//! Linux camera permission requests through the XDG Camera portal.

use std::{
    future::Future,
    io,
    ops::Deref,
    os::fd::OwnedFd,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

use ashpd::{
    Error as PortalError, PortalError as PortalDbusError,
    desktop::{Response, ResponseError, camera::Camera},
    zbus::{self, wire::Type},
};
use futures_util::{StreamExt, future::Either};
use serde::Serialize;
use tokio::sync::watch;

const CAMERA_PERMISSION_TIMEOUT: Duration = Duration::from_secs(120);
const CAMERA_PORTAL_CONTROL_TIMEOUT: Duration = Duration::from_secs(10);
const CAMERA_PORTAL_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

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
    /// The granted request could not open its scoped PipeWire remote.
    Denied(String),
    /// The portal request response reported cancellation.
    Cancelled(String),
    /// The portal rejected the application's access request by policy.
    Restricted(String),
    Failed(String),
}

/// Cancellable camera-consent request. Dropping it cancels the worker and
/// closes any pending XDG Camera portal interaction.
pub struct LinuxCameraPermissionRequest {
    receiver: Receiver<LinuxCameraPermissionOutcome>,
    cancel: watch::Sender<bool>,
}

impl LinuxCameraPermissionRequest {
    /// Cancels an in-flight request. The response receiver remains usable and
    /// will report `Cancelled` after the Portal interaction has been closed.
    pub fn cancel(&self) {
        let _ = self.cancel.send(true);
    }
}

impl Deref for LinuxCameraPermissionRequest {
    type Target = Receiver<LinuxCameraPermissionOutcome>;

    fn deref(&self) -> &Self::Target {
        &self.receiver
    }
}

impl Drop for LinuxCameraPermissionRequest {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Serialize, Type, Debug)]
#[zbus(signature = "dict", crate = "ashpd::zbus::wire")]
struct CameraAccessRequestOptions {
    #[serde(with = "zbus::wire::as_variant")]
    handle_token: String,
}

/// Linux has no app-facing microphone consent portal. PipeWire/WirePlumber
/// evaluates host or sandbox policy when the caller starts its input stream;
/// this value is informational and is not an authorization grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinuxMicrophonePermissionDecision {
    EnforcedWhenPipeWireStreamStarts,
}

/// Starts the explicit Camera portal request off the caller's UI thread.
pub fn request_camera_access() -> io::Result<LinuxCameraPermissionRequest> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let (cancel, cancel_receiver) = watch::channel(false);
    thread::Builder::new()
        .name("superiorteams-camera-permission".to_owned())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(request_camera_access_inner(cancel_receiver)),
                Err(error) => LinuxCameraPermissionOutcome::Failed(format!(
                    "could not create Camera portal runtime: {error}"
                )),
            };
            let _ = sender.send(outcome);
        })?;
    Ok(LinuxCameraPermissionRequest { receiver, cancel })
}

async fn request_camera_access_inner(
    mut cancel: watch::Receiver<bool>,
) -> LinuxCameraPermissionOutcome {
    let connection = match run_until_cancelled(
        &mut cancel,
        tokio::time::timeout(CAMERA_PERMISSION_TIMEOUT, zbus::Connection::session()),
    )
    .await
    {
        Ok(Ok(Ok(connection))) => connection,
        Ok(Ok(Err(error))) => {
            return LinuxCameraPermissionOutcome::Failed(format!(
                "XDG Camera portal is unavailable: {error}"
            ));
        }
        Ok(Err(_)) => {
            return LinuxCameraPermissionOutcome::Failed(
                "timed out connecting to the XDG Camera portal".into(),
            );
        }
        Err(()) => return cancelled_camera_request("while connecting to the XDG Camera portal"),
    };

    let camera = match run_until_cancelled(&mut cancel, Camera::with_connection(connection.clone()))
        .await
    {
        Ok(Ok(camera)) => camera,
        Ok(Err(error)) => {
            return LinuxCameraPermissionOutcome::Failed(format!(
                "XDG Camera portal is unavailable: {error}"
            ));
        }
        Err(()) => return cancelled_camera_request("while connecting to the XDG Camera portal"),
    };

    match run_until_cancelled(
        &mut cancel,
        tokio::time::timeout(CAMERA_PERMISSION_TIMEOUT, camera.is_present()),
    )
    .await
    {
        Ok(Ok(Ok(true))) => {}
        Ok(Ok(Ok(false))) => {
            return LinuxCameraPermissionOutcome::Failed(
                "XDG Camera portal reports no camera devices".into(),
            );
        }
        Ok(Ok(Err(error))) => {
            return LinuxCameraPermissionOutcome::Failed(format!(
                "could not query XDG Camera portal devices: {error}"
            ));
        }
        Ok(Err(_)) => {
            return LinuxCameraPermissionOutcome::Failed(
                "timed out querying XDG Camera portal devices".into(),
            );
        }
        Err(()) => return cancelled_camera_request("while checking camera availability"),
    }

    match request_camera_permission(&camera, connection, &mut cancel).await {
        Ok(()) => {}
        Err(CameraPermissionRequestError::Cancelled(reason)) => {
            return LinuxCameraPermissionOutcome::Cancelled(reason);
        }
        Err(CameraPermissionRequestError::Failed(reason)) => {
            return LinuxCameraPermissionOutcome::Failed(reason);
        }
        Err(CameraPermissionRequestError::Portal(error)) => {
            return map_camera_access_error(error);
        }
    }

    match run_until_cancelled(
        &mut cancel,
        tokio::time::timeout(
            CAMERA_PERMISSION_TIMEOUT,
            camera.open_pipe_wire_remote(Default::default()),
        ),
    )
    .await
    {
        Ok(Ok(Ok(remote))) => {
            LinuxCameraPermissionOutcome::Granted(LinuxCameraAccessGrant { remote })
        }
        Ok(Ok(Err(error))) => map_camera_remote_error(error),
        Ok(Err(_)) => LinuxCameraPermissionOutcome::Failed(
            "timed out opening the camera-scoped PipeWire remote".into(),
        ),
        Err(()) => cancelled_camera_request("while opening the camera-scoped PipeWire remote"),
    }
}

fn cancelled_camera_request(stage: &str) -> LinuxCameraPermissionOutcome {
    LinuxCameraPermissionOutcome::Cancelled(format!(
        "XDG Camera permission request was cancelled {stage}"
    ))
}

async fn run_until_cancelled<T>(
    cancel: &mut watch::Receiver<bool>,
    operation: impl Future<Output = T>,
) -> Result<T, ()> {
    match futures_util::future::select(
        Box::pin(wait_for_camera_cancellation(cancel)),
        Box::pin(operation),
    )
    .await
    {
        Either::Left(((), _)) => Err(()),
        Either::Right((result, _)) => Ok(result),
    }
}

async fn wait_for_camera_cancellation(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            return;
        }
    }
}

enum CameraPermissionRequestError {
    Portal(PortalError),
    Cancelled(String),
    Failed(String),
}

async fn request_camera_permission(
    camera: &Camera,
    connection: zbus::Connection,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), CameraPermissionRequestError> {
    let token = next_camera_request_token().map_err(CameraPermissionRequestError::Failed)?;
    let request_path = camera_request_object_path(&connection, &token)
        .map_err(CameraPermissionRequestError::Failed)?;
    let mut request_proxy = match run_until_cancelled(
        cancel,
        tokio::time::timeout(
            CAMERA_PORTAL_CONTROL_TIMEOUT,
            zbus::Proxy::new(
                &connection,
                "org.freedesktop.portal.Desktop",
                request_path.clone(),
                "org.freedesktop.portal.Request",
            ),
        ),
    )
    .await
    {
        Ok(Ok(Ok(proxy))) => proxy,
        Ok(Ok(Err(error))) => {
            return Err(CameraPermissionRequestError::Failed(format!(
                "could not open XDG Camera request handle: {error}"
            )));
        }
        Ok(Err(_)) => {
            return Err(CameraPermissionRequestError::Failed(
                "timed out opening XDG Camera request handle".into(),
            ));
        }
        Err(()) => {
            return Err(CameraPermissionRequestError::Cancelled(
                "XDG Camera permission request was cancelled while opening its request handle"
                    .into(),
            ));
        }
    };
    let mut signals = match run_until_cancelled(
        cancel,
        tokio::time::timeout(
            CAMERA_PORTAL_CONTROL_TIMEOUT,
            request_proxy.receive_signal("Response"),
        ),
    )
    .await
    {
        Ok(Ok(Ok(signals))) => signals,
        Ok(Ok(Err(error))) => {
            return Err(CameraPermissionRequestError::Failed(format!(
                "could not subscribe to XDG Camera permission response: {error}"
            )));
        }
        Ok(Err(_)) => {
            return Err(CameraPermissionRequestError::Failed(
                "timed out subscribing to XDG Camera permission response".into(),
            ));
        }
        Err(()) => {
            return Err(CameraPermissionRequestError::Cancelled(
                "XDG Camera permission request was cancelled while subscribing to its response"
                    .into(),
            ));
        }
    };

    let options = CameraAccessRequestOptions {
        handle_token: token,
    };
    let call_result = tokio::time::timeout(
        CAMERA_PORTAL_CONTROL_TIMEOUT,
        camera.call_method("AccessCamera", &options),
    )
    .await;
    let reply = match call_result {
        Ok(Ok(reply)) => reply,
        Ok(Err(error)) => {
            return Err(CameraPermissionRequestError::Portal(error.into()));
        }
        Err(_) => {
            let reason = close_camera_request_and_preserve(
                "timed out starting the XDG Camera permission request".into(),
                || close_camera_permission_request(&request_proxy),
            )
            .await;
            return Err(CameraPermissionRequestError::Failed(reason));
        }
    };
    let returned_path = reply
        .body()
        .deserialize::<zbus::OwnedObjectPath>()
        .map_err(|error| {
            CameraPermissionRequestError::Failed(format!(
                "XDG Camera portal returned an invalid request handle: {error}"
            ))
        })?;
    if *cancel.borrow() {
        let reason = close_camera_request_and_preserve(
            "XDG Camera permission request was cancelled by the caller".into(),
            || close_camera_permission_request_at(&connection, returned_path.clone()),
        )
        .await;
        return Err(CameraPermissionRequestError::Cancelled(reason));
    }
    if returned_path != request_path {
        // Older portals may not honor `handle_token`. Follow the returned
        // handle as recommended by the Request interface and replace the
        // pre-subscribed signal stream before waiting for the response.
        drop(signals);
        request_proxy = match run_until_cancelled(
            cancel,
            tokio::time::timeout(
                CAMERA_PORTAL_CONTROL_TIMEOUT,
                zbus::Proxy::new(
                    &connection,
                    "org.freedesktop.portal.Desktop",
                    returned_path.clone(),
                    "org.freedesktop.portal.Request",
                ),
            ),
        )
        .await
        {
            Ok(Ok(Ok(proxy))) => proxy,
            Ok(Ok(Err(error))) => {
                let reason = close_camera_request_and_preserve(
                    format!("could not open returned XDG Camera request handle: {error}"),
                    || close_camera_permission_request_at(&connection, returned_path.clone()),
                )
                .await;
                return Err(CameraPermissionRequestError::Failed(reason));
            }
            Ok(Err(_)) => {
                let reason = close_camera_request_and_preserve(
                    "timed out opening returned XDG Camera request handle".into(),
                    || close_camera_permission_request_at(&connection, returned_path.clone()),
                )
                .await;
                return Err(CameraPermissionRequestError::Failed(reason));
            }
            Err(()) => {
                let reason = close_camera_request_and_preserve(
                    "XDG Camera permission request was cancelled while following its returned handle"
                        .into(),
                    || close_camera_permission_request_at(&connection, returned_path.clone()),
                )
                .await;
                return Err(CameraPermissionRequestError::Cancelled(reason));
            }
        };
        signals = match run_until_cancelled(
            cancel,
            tokio::time::timeout(
                CAMERA_PORTAL_CONTROL_TIMEOUT,
                request_proxy.receive_signal("Response"),
            ),
        )
        .await
        {
            Ok(Ok(Ok(signals))) => signals,
            Ok(Ok(Err(error))) => {
                let reason = close_camera_request_and_preserve(
                    format!("could not subscribe to returned XDG Camera request response: {error}"),
                    || close_camera_permission_request(&request_proxy),
                )
                .await;
                return Err(CameraPermissionRequestError::Failed(reason));
            }
            Ok(Err(_)) => {
                let reason = close_camera_request_and_preserve(
                    "timed out subscribing to returned XDG Camera request response".into(),
                    || close_camera_permission_request(&request_proxy),
                )
                .await;
                return Err(CameraPermissionRequestError::Failed(reason));
            }
            Err(()) => {
                let reason = close_camera_request_and_preserve(
                    "XDG Camera permission request was cancelled while following its returned handle"
                        .into(),
                    || close_camera_permission_request(&request_proxy),
                )
                .await;
                return Err(CameraPermissionRequestError::Cancelled(reason));
            }
        };
    }

    let signal = match futures_util::future::select(
        Box::pin(wait_for_camera_cancellation(cancel)),
        Box::pin(tokio::time::timeout(
            CAMERA_PERMISSION_TIMEOUT,
            signals.next(),
        )),
    )
    .await
    {
        Either::Left(((), _)) => {
            let reason = close_camera_request_and_preserve(
                "XDG Camera permission request was cancelled by the caller".into(),
                || close_camera_permission_request(&request_proxy),
            )
            .await;
            return Err(CameraPermissionRequestError::Cancelled(reason));
        }
        Either::Right((signal, _)) => signal,
    };
    let message = match signal {
        Ok(Some(message)) => message,
        Ok(None) => {
            return Err(CameraPermissionRequestError::Failed(
                "XDG Camera portal closed the permission request without a response".into(),
            ));
        }
        Err(_) => {
            let reason = close_camera_request_and_preserve(
                "timed out waiting for XDG Camera permission".into(),
                || close_camera_permission_request(&request_proxy),
            )
            .await;
            return Err(CameraPermissionRequestError::Failed(reason));
        }
    };
    let response = message
        .body()
        .deserialize::<Response<()>>()
        .map_err(|error| {
            CameraPermissionRequestError::Failed(format!(
                "could not read XDG Camera permission response: {error}"
            ))
        })?;
    match response {
        Response::Ok(()) => Ok(()),
        Response::Err(error) => Err(CameraPermissionRequestError::Portal(PortalError::Response(
            error,
        ))),
    }
}

fn next_camera_request_token() -> Result<String, String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|error| {
        format!("could not generate a secure XDG Camera request token: {error}")
    })?;
    let mut token = String::with_capacity("superiorteams_camera_".len() + random.len() * 2);
    token.push_str("superiorteams_camera_");
    for byte in random {
        token.push(char::from(HEX[usize::from(byte >> 4)]));
        token.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(token)
}

fn camera_request_object_path(
    connection: &zbus::Connection,
    token: &str,
) -> Result<zbus::OwnedObjectPath, String> {
    let unique_name = connection
        .unique_name()
        .ok_or_else(|| "D-Bus session connection has no unique name".to_owned())?;
    let sender = unique_name
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    zbus::OwnedObjectPath::try_from(format!(
        "/org/freedesktop/portal/desktop/request/{sender}/{token}"
    ))
    .map_err(|error| format!("could not construct XDG Camera request path: {error}"))
}

async fn close_camera_permission_request(proxy: &zbus::Proxy<'_>) -> Result<(), String> {
    proxy
        .call_method("Close", &())
        .await
        .map(|_| ())
        .map_err(|error| format!("could not close XDG Camera permission request: {error}"))
}

async fn close_camera_permission_request_at(
    connection: &zbus::Connection,
    request_path: zbus::OwnedObjectPath,
) -> Result<(), String> {
    let proxy = tokio::time::timeout(
        CAMERA_PORTAL_CONTROL_TIMEOUT,
        zbus::Proxy::new(
            connection,
            "org.freedesktop.portal.Desktop",
            request_path,
            "org.freedesktop.portal.Request",
        ),
    )
    .await
    .map_err(|_| "timed out opening returned XDG Camera request handle".to_owned())?
    .map_err(|error| format!("could not open returned XDG Camera request handle: {error}"))?;
    close_camera_permission_request(&proxy).await
}

async fn close_camera_request_and_preserve<F, Fut>(reason: String, close: F) -> String
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let close_result = tokio::time::timeout(CAMERA_PORTAL_CLOSE_TIMEOUT, close())
        .await
        .unwrap_or_else(|_| Err("timed out closing XDG Camera permission request".into()));
    preserve_camera_timeout_after_close(reason, close_result)
}

fn preserve_camera_timeout_after_close(reason: String, close_result: Result<(), String>) -> String {
    match close_result {
        Ok(()) => reason,
        Err(close_error) => format!("{reason}; Portal request cleanup failed: {close_error}"),
    }
}

fn map_camera_request_error(error: PortalError) -> LinuxCameraPermissionOutcome {
    match error {
        PortalError::Portal(PortalDbusError::NotAllowed(reason)) => {
            LinuxCameraPermissionOutcome::Restricted(format!(
                "XDG Camera access request is restricted: {reason}"
            ))
        }
        error => LinuxCameraPermissionOutcome::Failed(format!(
            "XDG Camera access request failed: {error}"
        )),
    }
}

fn map_camera_access_error(error: PortalError) -> LinuxCameraPermissionOutcome {
    match error {
        PortalError::Response(_) => map_camera_response_error(error),
        error => map_camera_request_error(error),
    }
}

fn map_camera_response_error(error: PortalError) -> LinuxCameraPermissionOutcome {
    match error {
        PortalError::Response(ResponseError::Cancelled) => LinuxCameraPermissionOutcome::Cancelled(
            "XDG Camera permission request was cancelled".into(),
        ),
        PortalError::Response(ResponseError::Other) => LinuxCameraPermissionOutcome::Failed(
            "XDG Camera permission request ended without a grant".into(),
        ),
        error => LinuxCameraPermissionOutcome::Failed(format!(
            "XDG Camera permission response failed: {error}"
        )),
    }
}

fn map_camera_remote_error(error: PortalError) -> LinuxCameraPermissionOutcome {
    match error {
        PortalError::Portal(PortalDbusError::NotAllowed(reason)) => {
            LinuxCameraPermissionOutcome::Denied(format!(
                "PipeWire camera remote refused access after consent: {reason}"
            ))
        }
        error => LinuxCameraPermissionOutcome::Failed(format!(
            "camera permission was granted but PipeWire remote creation failed: {error}"
        )),
    }
}

#[cfg(feature = "test-fault-injection")]
pub mod test_support {
    use super::*;

    pub enum CameraPortalErrorCase {
        CancelledResponse,
        OtherResponse,
        RequestDenied(String),
        RemoteDenied(String),
    }

    pub fn classify_camera_portal_error(
        error: CameraPortalErrorCase,
    ) -> LinuxCameraPermissionOutcome {
        match error {
            CameraPortalErrorCase::CancelledResponse => {
                map_camera_access_error(PortalError::Response(ResponseError::Cancelled))
            }
            CameraPortalErrorCase::OtherResponse => {
                map_camera_access_error(PortalError::Response(ResponseError::Other))
            }
            CameraPortalErrorCase::RequestDenied(reason) => {
                map_camera_request_error(PortalError::Portal(PortalDbusError::NotAllowed(reason)))
            }
            CameraPortalErrorCase::RemoteDenied(reason) => {
                map_camera_remote_error(PortalError::Portal(PortalDbusError::NotAllowed(reason)))
            }
        }
    }

    pub fn timeout_cleanup_failure(
        reason: impl Into<String>,
        close_error: impl Into<String>,
    ) -> String {
        preserve_camera_timeout_after_close(reason.into(), Err(close_error.into()))
    }

    pub fn permission_request_drop_signals_cancellation() -> bool {
        let (_response_sender, receiver) = mpsc::sync_channel(1);
        let (cancel, cancel_receiver) = watch::channel(false);
        let request = LinuxCameraPermissionRequest { receiver, cancel };
        drop(request);
        *cancel_receiver.borrow()
    }

    pub fn explicit_cancel_signals_worker() -> bool {
        let (_response_sender, receiver) = mpsc::sync_channel(1);
        let (cancel, cancel_receiver) = watch::channel(false);
        let request = LinuxCameraPermissionRequest { receiver, cancel };
        request.cancel();
        *cancel_receiver.borrow()
    }

    pub fn cancellation_preempts_pending_operation() -> bool {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(_) => return false,
        };
        runtime.block_on(async {
            let (cancel_sender, mut cancel_receiver) = watch::channel(false);
            let _ = cancel_sender.send(true);
            run_until_cancelled(&mut cancel_receiver, std::future::pending::<()>())
                .await
                .is_err()
        })
    }

    pub fn request_close_is_called_on_timeout() -> bool {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(_) => return false,
        };
        runtime.block_on(async {
            let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let close_called = std::sync::Arc::clone(&called);
            let _ = close_camera_request_and_preserve("timed out".into(), || async move {
                close_called.store(true, std::sync::atomic::Ordering::Release);
                Ok(())
            })
            .await;
            called.load(std::sync::atomic::Ordering::Acquire)
        })
    }

    pub fn camera_access_options_signature() -> String {
        <CameraAccessRequestOptions as Type>::SIGNATURE.to_string()
    }

    pub fn camera_request_token() -> Result<String, String> {
        next_camera_request_token()
    }
}
