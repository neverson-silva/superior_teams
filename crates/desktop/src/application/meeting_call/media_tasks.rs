//! Bounded background tasks for native capture and device state changes.
use super::*;

pub(super) fn spawn_microphone_capture(
    revision: u64,
    initial: bool,
    enabled: bool,
    commands: std::sync::mpsc::SyncSender<VoiceIoCommand>,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    tokio::spawn(async move {
        let (reply, ready) = tokio::sync::oneshot::channel();
        let send_result = tokio::task::spawn_blocking(move || {
            commands
                .send(VoiceIoCommand::EnsureMicrophoneCapture(reply))
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result);
        let result = match send_result {
            Ok(()) => ready
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result),
            Err(error) => Err(error),
        };
        let _ = results.send(MeetingMediaControlResult::MicrophoneCapture {
            revision,
            initial,
            enabled,
            result,
        });
    });
}

pub(super) fn spawn_camera_capture(
    revision: u64,
    generation: u64,
    current_camera_generation: &Arc<AtomicU64>,
    previous_worker: Option<LocalVideoWorker>,
    camera_device_id: Option<String>,
    events: mpsc::Sender<LocalVideoEvent>,
    failures: mpsc::UnboundedSender<LocalVideoFailure>,
    media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    current_camera_generation.store(generation, Ordering::Release);
    let current_camera_generation = current_camera_generation.clone();
    tokio::spawn(async move {
        if let Some(worker) = previous_worker {
            worker.stop().await;
        }
        if current_camera_generation.load(Ordering::Acquire) != generation || results.is_closed() {
            return;
        }
        let result = start_local_camera_worker(
            generation,
            current_camera_generation,
            camera_device_id.as_deref(),
            events,
            failures,
            media_effects,
        )
        .await;
        let send_result = results.send(MeetingMediaControlResult::CameraCapture {
            revision,
            generation,
            result,
        });
        if let Err(error) = send_result
            && let MeetingMediaControlResult::CameraCapture {
                result: Ok(worker), ..
            } = error.0
        {
            spawn_camera_worker_stop(worker);
        }
    });
}

pub(super) fn spawn_microphone_state_request(
    revision: u64,
    enabled: bool,
    sequence: u32,
    auth: AuthService,
    url: String,
    body: Value,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    tokio::spawn(async move {
        let result = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(auth).post_json(&url, body),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_mute",
                "Teams não respondeu à alteração do microfone.",
            )
        })
        .and_then(|result| result);
        let _ = results.send(MeetingMediaControlResult::MicrophoneState {
            revision,
            enabled,
            sequence,
            result,
        });
    });
}

pub(super) fn spawn_camera_direction_request(
    revision: u64,
    generation: u64,
    enabled: bool,
    request_id: u32,
    mid: String,
    auth: AuthService,
    url: String,
    body: Value,
    results: mpsc::UnboundedSender<MeetingMediaControlResult>,
) {
    tokio::spawn(async move {
        let result = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(auth).post_json(&url, body),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "meeting_camera_negotiation",
                "O servidor de mídia não respondeu à alteração da câmera.",
            )
        })
        .and_then(|result| result);
        let _ = results.send(MeetingMediaControlResult::CameraDirection {
            revision,
            generation,
            enabled,
            request_id,
            mid,
            result,
        });
    });
}

pub(super) fn spawn_camera_worker_stop(worker: LocalVideoWorker) {
    tokio::spawn(async move {
        worker.stop().await;
    });
}

pub(super) fn spawn_camera_send_capabilities(
    auth: AuthService,
    url: String,
    mid: String,
    request_id: u32,
) {
    tokio::spawn(async move {
        let result = timeout(
            END_CALL_TIMEOUT,
            TeamsSignalingClient::new(auth)
                .post_json(&url, video_send_capabilities_request(&mid, request_id)),
        )
        .await;
        let outcome = match result {
            Ok(Ok(_)) => "accepted",
            Ok(Err(_)) => "error",
            Err(_) => "timeout",
        };
        crate::startup_trace::meeting_event(
            "meeting_media_stage",
            crate::startup_trace::generation(),
            "meeting-call",
            &format!("kind=camera stage=send_capabilities outcome={outcome}"),
        );
    });
}
