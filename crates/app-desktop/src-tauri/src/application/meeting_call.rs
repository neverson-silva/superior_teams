use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Arc, mpsc as std_mpsc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use session::Session;
use superiorteams_media_engine::{
    MediaEngine, NoiseSuppression, VideoBackgroundImage, VideoSourceId, VideoSourceKind,
    VoiceProcessingSettings,
};
use superiorteams_teams_signaling::{
    background::{BackgroundCache, BackgroundChoice},
    captions::BotAction,
    reaction::Reaction,
    recording::{Consent, RecordingCommand, RecordingKind, RecordingStatus, StopScope},
    roster::Roster,
    signaling::{Callee, Conversation, MeetingTarget, Participant, Signaling},
    trouter_events::{CallEvent, CallbackLinks},
};
use tauri::{Emitter, WebviewWindow};
use tokio::sync::{Mutex, mpsc::UnboundedSender, oneshot};

use crate::{
    application::{
        meeting_voice::VoiceSettings,
        rtc_meeting::{MeetingEvent, RtcMeeting, VideoSettings},
    },
    errors::AppError,
    infrastructure::remote::meeting_signaling::MeetingSignaling,
};

struct ActiveCall {
    generation: String,
    commands: UnboundedSender<MeetingControl>,
    organizer: Arc<AtomicBool>,
    window: WebviewWindow,
}

enum MeetingControl {
    Microphone(bool, oneshot::Sender<Result<(), AppError>>),
    MicProcessing(
        VoiceProcessingSettings,
        oneshot::Sender<Result<(), AppError>>,
    ),
    CameraEffects(MeetingCameraEffects, oneshot::Sender<Result<(), AppError>>),
    BackgroundBlur(bool, oneshot::Sender<Result<(), AppError>>),
    BackgroundImage(
        Option<Arc<VideoBackgroundImage>>,
        oneshot::Sender<Result<(), AppError>>,
    ),
    Camera(bool, Option<String>, oneshot::Sender<Result<(), AppError>>),
    AudioDevice(String, String, oneshot::Sender<Result<(), AppError>>),
    SelectCamera(String, oneshot::Sender<Result<(), AppError>>),
    Share(VideoSourceId, bool, oneshot::Sender<Result<(), AppError>>),
    StopShare(oneshot::Sender<Result<(), AppError>>),
    RaiseHand(bool, oneshot::Sender<Result<(), AppError>>),
    Reaction(String, oneshot::Sender<Result<(), AppError>>),
    Invite(Vec<Callee>, oneshot::Sender<Result<(), AppError>>),
    Captions(bool, oneshot::Sender<Result<(), AppError>>),
    Recording(bool, String, oneshot::Sender<Result<(), AppError>>),
    Consent(oneshot::Sender<Result<(), AppError>>),
    EndMeeting(oneshot::Sender<Result<(), AppError>>),
    Leave(oneshot::Sender<Result<(), AppError>>),
}

#[derive(Clone)]
struct MeetingApiContext {
    api: Arc<Signaling>,
    conversation: Conversation,
    participant: Participant,
    target: MeetingTarget,
    links: CallbackLinks,
}

#[derive(Clone)]
struct StoredFrame {
    revision: u64,
    pixels: StoredPixels,
}

#[derive(Clone)]
enum StoredPixels {
    Bgra(Arc<BgraVideoFrame>),
    I420(Arc<Yuv420Frame>),
}

struct BgraVideoFrame {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

struct Yuv420Frame {
    width: u32,
    height: u32,
    chroma_width: u32,
    chroma_height: u32,
    pixels: Vec<u8>,
}

pub enum FrameRead {
    Missing,
    Unchanged(u64),
    UpdatedBgra(u64, u32, u32, Vec<u8>),
    UpdatedI420(u64, u32, u32, u32, u32, Vec<u8>),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingBackgroundOption {
    pub id: String,
    pub name: String,
    pub thumbnail_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingCameraOption {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingAudioDeviceOption {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingPrejoinParticipant {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingCameraEffects {
    pub auto_framing: bool,
    pub adjust_brightness: bool,
    pub soft_focus: bool,
    pub soft_focus_strength: u8,
}

#[derive(Clone)]
struct ResolvedBackground {
    choice: BackgroundChoice,
    image: Option<Arc<VideoBackgroundImage>>,
}

struct ActivePreview {
    generation: u64,
    source: VideoSourceId,
    stop: Arc<AtomicBool>,
    handoff_sender: SyncSender<(
        SyncSender<superiorteams_media_engine::core::frame::VideoFrame>,
        SyncSender<()>,
    )>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[derive(Clone)]
pub struct MeetingCallManager {
    active: Arc<Mutex<Option<ActiveCall>>>,
    frames: Arc<std::sync::Mutex<std::collections::HashMap<String, StoredFrame>>>,
    next_frame_revision: Arc<AtomicU64>,
    background_cache: BackgroundCache,
    preview: Arc<Mutex<Option<ActivePreview>>>,
    preview_background: Arc<Mutex<ResolvedBackground>>,
    preview_effects: Arc<Mutex<MeetingCameraEffects>>,
    preview_processing: Arc<std::sync::Mutex<superiorteams_media_engine::VideoProcessingSettings>>,
    preview_background_image: Arc<std::sync::Mutex<Option<Arc<VideoBackgroundImage>>>>,
    preview_background_revision: Arc<AtomicU64>,
    next_preview_generation: Arc<AtomicU64>,
}

impl MeetingCallManager {
    pub fn new(cache_directory: PathBuf) -> Self {
        Self {
            active: Arc::new(Mutex::new(None)),
            frames: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            next_frame_revision: Arc::new(AtomicU64::new(0)),
            background_cache: BackgroundCache::new(cache_directory),
            preview: Arc::new(Mutex::new(None)),
            preview_background: Arc::new(Mutex::new(ResolvedBackground {
                choice: BackgroundChoice::None,
                image: None,
            })),
            preview_effects: Arc::new(Mutex::new(MeetingCameraEffects::default())),
            preview_processing: Arc::new(std::sync::Mutex::new(
                superiorteams_media_engine::VideoProcessingSettings::default(),
            )),
            preview_background_image: Arc::new(std::sync::Mutex::new(None)),
            preview_background_revision: Arc::new(AtomicU64::new(0)),
            next_preview_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn cameras(&self) -> Result<Vec<MeetingCameraOption>, AppError> {
        MediaEngine::for_host()
            .realtime_video_io()
            .discover_cameras()
            .map(|cameras| {
                let default_id = cameras
                    .iter()
                    .find(|camera| camera.available)
                    .map(|camera| camera.id.clone());
                cameras
                    .into_iter()
                    .map(|camera| MeetingCameraOption {
                        is_default: default_id.as_deref() == Some(camera.id.as_str()),
                        id: camera.id,
                        name: camera.name,
                    })
                    .collect()
            })
            .map_err(|error| AppError::new("meeting_camera_devices", error.to_string()))
    }

    pub fn prejoin_audio_devices(&self) -> Result<Vec<MeetingAudioDeviceOption>, AppError> {
        use superiorteams_media_engine::{AudioDirection, AudioEndpoints, MediaEngine};

        MediaEngine::for_host()
            .devices()
            .discover_devices(AudioEndpoints)
            .map(|devices| {
                devices
                    .into_iter()
                    .map(|device| MeetingAudioDeviceOption {
                        id: device.id,
                        name: device.name,
                        kind: match device.direction {
                            AudioDirection::Input => "audioinput",
                            AudioDirection::Output => "audiooutput",
                        }
                        .to_owned(),
                        is_default: device.is_default,
                    })
                    .collect()
            })
            .map_err(|error| AppError::new("meeting_audio_devices", error.to_string()))
    }

    /// Queries only the existing roster before join. This temporary signaling
    /// engine does not negotiate audio/video and is stopped after the snapshot.
    pub async fn prejoin_participants(
        &self,
        session: Session,
        join_url: String,
        meeting_data: Option<Value>,
    ) -> Result<Vec<MeetingPrejoinParticipant>, AppError> {
        let signaling = MeetingSignaling::open(session, true)
            .await
            .map_err(|error| AppError::new("meeting_roster_unavailable", error.to_string()))?;
        let result = signaling
            .preview_roster(meeting_data.as_ref(), &join_url)
            .await;
        signaling.close().await;
        result
            .map(|participants| {
                participants
                    .into_iter()
                    .take(64)
                    .map(|person| MeetingPrejoinParticipant {
                        id: person.mri,
                        name: person.display_name,
                    })
                    .collect()
            })
            .map_err(|error| {
                AppError::new(
                    "meeting_roster_unavailable",
                    format!("Não foi possível consultar quem já está na reunião: {error}"),
                )
            })
    }

    pub async fn set_preview_background(
        &self,
        session: Option<&Session>,
        background_choice: Option<&str>,
        background_image_path: Option<&str>,
    ) -> Result<(), AppError> {
        let revision = self
            .preview_background_revision
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let resolved = self
            .resolve_background(session, background_choice, background_image_path)
            .await?;
        if self.preview_background_revision.load(Ordering::Acquire) != revision {
            return Ok(());
        }
        let mut background = self.preview_background.lock().await;
        *background = resolved.clone();
        if let Ok(mut processing) = self.preview_processing.lock() {
            processing.background_blur =
                matches!(resolved.choice, BackgroundChoice::Blur) || resolved.image.is_some();
        }
        if let Ok(mut image) = self.preview_background_image.lock() {
            *image = resolved.image.clone();
        }
        Ok(())
    }

    pub async fn set_preview_effects(&self, effects: MeetingCameraEffects) {
        let effects = MeetingCameraEffects {
            soft_focus_strength: effects.soft_focus_strength.min(100),
            ..effects
        };
        // Keep the stored choice and the active capture in one ordered
        // critical section. A setting changed while capture is starting must
        // be applied when that capture becomes visible.
        let mut current_effects = self.preview_effects.lock().await;
        *current_effects = effects;
        if let Ok(mut processing) = self.preview_processing.lock() {
            processing.brightness = if effects.adjust_brightness { 1.12 } else { 1.0 };
            processing.soft_focus_strength = if effects.soft_focus {
                effects.soft_focus_strength as f32 / 100.0
            } else {
                0.0
            };
            processing.auto_framing = effects.auto_framing;
        }
    }

    pub async fn set_preview_mask_warmup(&self, _enabled: bool) {
        // Kept for the existing frontend command contract. Opening the effect
        // picker alone is not a failure and must not show the fallback notice.
    }

    pub async fn start_preview(
        &self,
        window: WebviewWindow,
        camera_id: Option<String>,
    ) -> Result<u64, AppError> {
        let generation = self.next_preview_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.stop_preview().await;
        use superiorteams_media_engine::{VideoCaptureRequest, VideoSourceId};

        let video = MediaEngine::for_host().realtime_video_io();
        let source = match camera_id.as_deref().filter(|id| !id.trim().is_empty()) {
            None => VideoSourceId::DefaultCamera,
            Some(id) if id.parse::<usize>().is_err() => {
                // AVFoundation IDs are stable. Let the adapter resolve them
                // directly instead of enumerating every camera before start.
                VideoSourceId::Camera(id.to_owned())
            }
            Some(id) => {
                // Numeric IDs are the legacy index-based UI contract.
                let cameras = video
                    .discover_cameras()
                    .map_err(|error| AppError::new("meeting_camera_devices", error.to_string()))?;
                let selected = id
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| cameras.get(index))
                    .filter(|camera| camera.available)
                    .ok_or_else(|| AppError::new(
                        "meeting_camera_unavailable",
                        "A câmera selecionada não está disponível. Atualize a lista e tente novamente.",
                    ))?;
                VideoSourceId::Camera(selected.id.clone())
            }
        };
        let request = VideoCaptureRequest {
            source: source.clone(),
            frames_per_second: 30,
            // A local preview should display the newest camera image instead
            // of building latency when UI conversion or effects take longer
            // than a capture interval.
            queue_capacity: 1,
        };
        let (handoff_sender, handoff_receiver) = std_mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = oneshot::channel::<Result<(), String>>();
        let stop = Arc::new(AtomicBool::new(false));
        let frames = self.frames.clone();
        let frame_revision = self.next_frame_revision.clone();
        let preview_processing = self.preview_processing.clone();
        let preview_background_image = self.preview_background_image.clone();
        let worker_stop = stop.clone();
        let worker_window = window.clone();
        let worker_preview_processing = preview_processing;
        let worker = std::thread::Builder::new()
            .name("meeting-native-camera-preview".into())
            .spawn(move || {
                use superiorteams_media_engine::MediaEngine;

                let mut ready_tx = Some(ready_tx);
                let video = MediaEngine::for_host().realtime_video_io();
                let mut capture = match video.start_capture(request) {
                    Ok(capture) => capture,
                    Err(error) => {
                        let message = error.to_string();
                        if let Some(sender) = ready_tx.take() {
                            let _ = sender.send(Err(message.clone()));
                        }
                        let _ = worker_window.emit(
                            "meeting-preview-update",
                            json!({"type":"error","message":message}),
                        );
                        return;
                    }
                };
                let mut announced_ready = false;
                let mut meeting_frames =
                    None::<SyncSender<superiorteams_media_engine::core::frame::VideoFrame>>;
                let mut handoff_stopped = None::<SyncSender<()>>;
                let mut preview_processor: Option<
                    Box<dyn superiorteams_media_engine::VideoPreviewProcessor>,
                > = None;
                let mut failed_processing =
                    None::<(superiorteams_media_engine::VideoProcessingSettings, std::time::Instant, u8)>;
                let mut applied_background: Option<Arc<VideoBackgroundImage>> = None;
                while !worker_stop.load(Ordering::Acquire) {
                    if meeting_frames.is_none()
                        && let Ok((frames, stopped)) = handoff_receiver.try_recv()
                    {
                        meeting_frames = Some(frames);
                        handoff_stopped = Some(stopped);
                        preview_processor = None;
                    }
                    match capture.try_next_frame() {
                        Ok(Some(frame)) => {
                            // Capture is live as soon as the first native
                            // frame arrives. Do not make camera-on wait for
                            // segmentation, Metal processing, or the CPU copy
                            // needed by the WebView preview.
                            if !announced_ready {
                                announced_ready = true;
                                if let Some(sender) = ready_tx.take() {
                                    let _ = sender.send(Ok(()));
                                }
                                let _ = worker_window
                                    .emit("meeting-preview-update", json!({"type":"ready"}));
                            }
                            if let Some(frames) = meeting_frames.as_ref() {
                                match frames.try_send(frame) {
                                    Ok(()) | Err(TrySendError::Full(_)) => {}
                                    Err(TrySendError::Disconnected(_)) => break,
                                }
                                continue;
                            }
                            let settings = worker_preview_processing
                                .lock()
                                .map(|settings| *settings)
                                .unwrap_or_default();
                            let background = preview_background_image
                                .lock()
                                .ok()
                                .and_then(|image| image.clone());
                            if background != applied_background {
                                applied_background = background.clone();
                                failed_processing = None;
                            }
                            let retry_processing = failed_processing
                                .filter(|(failed, retry_at, retries)| {
                                    *failed == settings
                                        && *retries == 0
                                        && std::time::Instant::now() >= *retry_at
                                })
                                .is_some();
                            let mut processed_with_effects = false;
                            let preview_result = if settings
                                == superiorteams_media_engine::VideoProcessingSettings::default()
                            {
                                preview_processor = None;
                                failed_processing = None;
                                video.copy_for_preview(&frame)
                            } else if failed_processing.is_some_and(|(failed, retry_at, retries)| {
                                failed == settings
                                    && (retries > 0 || std::time::Instant::now() < retry_at)
                            }) {
                                video.copy_for_preview(&frame)
                            } else {
                                processed_with_effects = true;
                                if retry_processing {
                                    // One retry recovers transient Vision/Metal
                                    // startup failures without repeatedly
                                    // rebuilding a persistently failing path.
                                    failed_processing = Some((
                                        settings,
                                        std::time::Instant::now(),
                                        1,
                                    ));
                                }
                                let processor = if let Some(processor) = preview_processor.as_mut()
                                {
                                    Ok(processor)
                                } else {
                                    video
                                        .open_preview_processor()
                                        .map(|processor| preview_processor.insert(processor))
                                };
                                match processor {
                                    Ok(processor) => {
                                        if let Err(error) =
                                            processor.set_background_image(background.clone())
                                        {
                                            Err(error)
                                        } else {
                                            processor.process_for_preview(&frame, settings)
                                        }
                                    }
                                    Err(error) => Err(error),
                                }
                            };
                            let preview_frame = match preview_result {
                                Ok(preview) => {
                                    if processed_with_effects && failed_processing.take().is_some() {
                                        let _ = worker_window.emit(
                                            "meeting-preview-update",
                                            json!({"type":"effects-restored"}),
                                        );
                                    }
                                    preview
                                }
                                Err(error) => {
                                    let retries = failed_processing
                                        .filter(|(failed, _, _)| *failed == settings)
                                        .map_or(0, |(_, _, retries)| retries);
                                    failed_processing = Some((
                                        settings,
                                        std::time::Instant::now()
                                            + std::time::Duration::from_secs(2),
                                        retries,
                                    ));
                                    preview_processor = None;
                                    let event_type = if background.is_some() {
                                        "background-unavailable"
                                    } else if settings.background_blur {
                                        "background-blur-unavailable"
                                    } else {
                                        "camera-effects-unavailable"
                                    };
                                    let _ = worker_window.emit(
                                        "meeting-preview-update",
                                        json!({"type":event_type,"message":error.to_string()}),
                                    );
                                    match video.copy_for_preview(&frame) {
                                        Ok(preview) => preview,
                                        Err(error) => {
                                            let message = error.to_string();
                                            if !announced_ready {
                                                if let Some(sender) = ready_tx.take() {
                                                    let _ = sender.send(Err(message.clone()));
                                                }
                                            }
                                            let _ = worker_window.emit(
                                                "meeting-preview-update",
                                                json!({"type":"error","message":message}),
                                            );
                                            break;
                                        }
                                    }
                                }
                            };
                            {
                                let width = preview_frame.width;
                                let height = preview_frame.height;
                                let stored_pixels = match preview_frame.format {
                                    superiorteams_media_engine::VideoPreviewPixelFormat::Bgra8 => {
                                        StoredPixels::Bgra(Arc::new(BgraVideoFrame {
                                            width,
                                            height,
                                            pixels: preview_frame.pixels,
                                        }))
                                    }
                                    superiorteams_media_engine::VideoPreviewPixelFormat::I420 => {
                                        StoredPixels::I420(Arc::new(Yuv420Frame {
                                            width,
                                            height,
                                            chroma_width: preview_frame.chroma_width,
                                            chroma_height: preview_frame.chroma_height,
                                            pixels: preview_frame.pixels,
                                        }))
                                    }
                                };
                                if let Ok(mut stored) = frames.lock() {
                                    let revision =
                                        frame_revision.fetch_add(1, Ordering::Relaxed) + 1;
                                    stored.insert(
                                        "local-preview".into(),
                                        StoredFrame {
                                            revision,
                                            pixels: stored_pixels,
                                        },
                                    );
                                    drop(stored);
                                    let _ = worker_window.emit(
                                        "meeting-preview-update",
                                        json!({"type":"frame","revision":revision}),
                                    );
                                }
                            }
                        }
                        Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                        Err(error) => {
                            let message = error.to_string();
                            if !announced_ready {
                                if let Some(sender) = ready_tx.take() {
                                    let _ = sender.send(Err(message.clone()));
                                }
                            }
                            let _ = worker_window.emit(
                                "meeting-preview-update",
                                json!({"type":"error","message":message}),
                            );
                            break;
                        }
                    }
                }
                let _ = capture.stop();
                if handoff_stopped.is_none()
                    && let Ok((_, stopped)) = handoff_receiver.try_recv()
                {
                    handoff_stopped = Some(stopped);
                }
                if let Some(stopped) = handoff_stopped {
                    let _ = stopped.try_send(());
                }
            })
            .map_err(|error| AppError::new("meeting_camera_start", error.to_string()))?;

        let mut preview = self.preview.lock().await;
        *preview = Some(ActivePreview {
            generation,
            source,
            stop,
            handoff_sender,
            worker: Some(worker),
        });
        drop(preview);
        match tokio::time::timeout(std::time::Duration::from_secs(15), ready_rx).await {
            Ok(Ok(Ok(()))) => Ok(generation),
            Ok(Ok(Err(message))) => {
                self.stop_preview_generation(generation).await;
                Err(AppError::new("meeting_camera_open", message))
            }
            Ok(Err(_)) => {
                self.stop_preview_generation(generation).await;
                Err(AppError::new(
                    "meeting_camera_open",
                    "A captura da câmera foi encerrada antes de iniciar.",
                ))
            }
            Err(_) => {
                self.stop_preview_generation(generation).await;
                Err(AppError::new(
                    "meeting_camera_timeout",
                    "A câmera não iniciou dentro do tempo esperado.",
                ))
            }
        }
    }

    pub async fn stop_preview(&self) {
        self.stop_preview_generation(0).await;
    }

    async fn handoff_preview_for_source(
        &self,
        source: &VideoSourceId,
    ) -> Option<(
        Receiver<superiorteams_media_engine::core::frame::VideoFrame>,
        Receiver<()>,
        bool,
    )> {
        let mut active = self.preview.lock().await;
        if !active
            .as_ref()
            .is_some_and(|preview| &preview.source == source)
        {
            return None;
        }
        let mut preview = active.take()?;
        drop(active);

        let (frames_sender, frames_receiver) = std_mpsc::sync_channel(1);
        let (stopped_sender, stopped_receiver) = std_mpsc::sync_channel(1);
        if preview
            .handoff_sender
            .try_send((frames_sender, stopped_sender))
            .is_err()
        {
            preview.stop.store(true, Ordering::Release);
            if let Some(worker) = preview.worker.take() {
                let _ = tokio::task::spawn_blocking(move || worker.join()).await;
            }
            return None;
        }

        // The capture worker now owns the live camera stream and will forward
        // native frames until the meeting drops its receiver. The UI lifecycle
        // cleanup may still send stop_preview for this generation, but the
        // preview has intentionally left that registry.
        preview.worker.take();
        let has_preview_frame = if let Ok(mut frames) = self.frames.lock() {
            let preview_frame = frames.get("local-preview").cloned();
            let has_preview_frame = preview_frame.is_some();
            if let Some(preview_frame) = preview_frame {
                frames.insert("local-camera".into(), preview_frame);
            }
            frames.remove("local-preview");
            has_preview_frame
        } else {
            false
        };
        Some((frames_receiver, stopped_receiver, has_preview_frame))
    }

    pub async fn stop_preview_generation(&self, generation: u64) {
        let removed = {
            let mut preview = self.preview.lock().await;
            let should_remove = preview
                .as_ref()
                .is_some_and(|preview| generation == 0 || preview.generation == generation);
            should_remove.then(|| preview.take()).flatten()
        };
        if let Some(mut removed) = removed {
            removed.stop.store(true, Ordering::Release);
            if let Some(worker) = removed.worker.take() {
                let _ = tokio::task::spawn_blocking(move || worker.join()).await;
            }
            if let Ok(mut frames) = self.frames.lock() {
                frames.remove("local-preview");
            }
        }
    }

    async fn resolve_background(
        &self,
        session: Option<&Session>,
        background_choice: Option<&str>,
        background_image_path: Option<&str>,
    ) -> Result<ResolvedBackground, AppError> {
        let choice = match background_choice {
            None | Some("none") => BackgroundChoice::None,
            Some("blur") => BackgroundChoice::Blur,
            Some("custom") => {
                let path = background_image_path
                    .filter(|path| !path.trim().is_empty())
                    .ok_or_else(|| {
                        AppError::new(
                            "meeting_background_missing",
                            "Escolha uma imagem para o plano de fundo.",
                        )
                    })?;
                BackgroundChoice::Image(PathBuf::from(path))
            }
            Some(id) => {
                let session = session.ok_or_else(|| {
                    AppError::new(
                        "meeting_background_auth",
                        "Entre novamente para carregar este plano de fundo.",
                    )
                })?;
                let mut catalog = self.background_cache.cached_catalog();
                if !catalog.iter().any(|background| background.id == id) {
                    catalog = self
                        .background_cache
                        .refresh_catalog(session)
                        .await
                        .map_err(|error| {
                            AppError::new(
                                "meeting_background_catalog",
                                format!("Não foi possível carregar o plano de fundo: {error}"),
                            )
                        })?;
                }
                let background = catalog
                    .into_iter()
                    .find(|background| background.id == id)
                    .ok_or_else(|| {
                        AppError::new(
                            "meeting_background_unknown",
                            "O plano de fundo selecionado não está disponível.",
                        )
                    })?;
                let path = self
                    .background_cache
                    .ensure_image(session, &background)
                    .await
                    .map_err(|error| {
                        AppError::new(
                            "meeting_background_download",
                            format!("Não foi possível preparar o plano de fundo: {error}"),
                        )
                    })?;
                BackgroundChoice::Image(path)
            }
        };

        let image = if let BackgroundChoice::Image(path) = &choice {
            let decoded = image::open(path).map_err(|error| {
                AppError::new(
                    "meeting_background_image",
                    format!("Não foi possível ler a imagem de fundo: {error}"),
                )
            })?;
            let decoded = if decoded.width().max(decoded.height()) > 1920 {
                decoded.resize(1920, 1920, image::imageops::FilterType::Triangle)
            } else {
                decoded
            };
            let rgba = decoded.to_rgba8();
            Some(Arc::new(
                VideoBackgroundImage::new(rgba.width(), rgba.height(), Arc::from(rgba.into_raw()))
                    .map_err(|error| {
                        AppError::new("meeting_background_image", error.to_string())
                    })?,
            ))
        } else {
            None
        };
        Ok(ResolvedBackground { choice, image })
    }

    pub async fn backgrounds(
        &self,
        session: &Session,
    ) -> Result<Vec<MeetingBackgroundOption>, AppError> {
        let cached = self.background_cache.cached_catalog();
        let catalog = if cached.is_empty() {
            self.background_cache
                .refresh_catalog(session)
                .await
                .map_err(|error| {
                    AppError::new(
                        "meeting_background_catalog",
                        format!("Não foi possível carregar os planos de fundo: {error}"),
                    )
                })?
        } else {
            cached
        };
        Ok(catalog
            .into_iter()
            .map(|background| MeetingBackgroundOption {
                id: background.id,
                name: background.name,
                thumbnail_url: background.thumbnail_url,
            })
            .collect())
    }

    pub async fn join(
        &self,
        window: WebviewWindow,
        session: Session,
        join_url: String,
        meeting_data: Option<Value>,
        camera_on: bool,
        microphone_on: bool,
        audio_mode: Option<String>,
        camera_id: Option<String>,
        camera_label: Option<String>,
        microphone_id: Option<String>,
        microphone_label: Option<String>,
        speaker_id: Option<String>,
        speaker_label: Option<String>,
        background_choice: Option<String>,
        background_image_path: Option<String>,
        camera_effects: Option<MeetingCameraEffects>,
    ) -> Result<(), AppError> {
        let audio_mode = audio_mode.unwrap_or_else(|| "computer".to_owned());
        if audio_mode != "computer" && audio_mode != "none" {
            return Err(AppError::new(
                "meeting_audio_mode_unavailable",
                "O modo de áudio selecionado não está disponível.",
            ));
        }
        let mut active = self.active.lock().await;
        if active.is_some() {
            return Err(AppError::new(
                "meeting_active",
                "Já existe uma reunião em andamento.",
            ));
        }

        let selected_background = self
            .resolve_background(
                Some(&session),
                background_choice.as_deref(),
                background_image_path.as_deref(),
            )
            .await?;
        let background_blur = matches!(selected_background.choice, BackgroundChoice::Blur)
            || selected_background.image.is_some();
        let selected_camera = camera_id.filter(|id| !id.trim().is_empty()).or_else(|| {
            camera_label
                .as_deref()
                .filter(|label| !label.trim().is_empty())
                .and_then(|label| {
                    self.cameras()
                        .ok()?
                        .into_iter()
                        .find(|camera| same_device_name(&camera.name, label))
                        .map(|camera| camera.id)
                })
        });
        let audio_devices = self.prejoin_audio_devices().unwrap_or_default();
        let microphone_id = resolve_meeting_audio_device(
            &audio_devices,
            "audioinput",
            microphone_id.as_deref(),
            microphone_label.as_deref(),
        );
        let speaker_id = resolve_meeting_audio_device(
            &audio_devices,
            "audiooutput",
            speaker_id.as_deref(),
            speaker_label.as_deref(),
        );
        let selected_input = microphone_id.clone();
        let selected_output = speaker_id.clone();
        let camera_source = selected_camera
            .as_ref()
            .map(|id| VideoSourceId::Camera(id.clone()))
            .unwrap_or(VideoSourceId::DefaultCamera);
        let camera_handoff = if camera_on {
            self.handoff_preview_for_source(&camera_source).await
        } else {
            None
        };
        let preview_handoff = camera_handoff.is_some();
        if !preview_handoff {
            // A mismatched camera or a camera-disabled meeting must release
            // the prejoin capture before a new native stream can open.
            self.stop_preview().await;
        }
        let (camera_frames, handoff_stopped, handoff_frame_ready) = match camera_handoff {
            Some((frames, stopped, frame_ready)) => {
                (Some(frames), Some(stopped), frame_ready)
            }
            None => (None, None, false),
        };
        let meeting = RtcMeeting::join(
            session,
            &join_url,
            meeting_data.as_ref(),
            VoiceSettings {
                enabled: audio_mode == "computer",
                unmuted: microphone_on,
                share_sound_enabled: false,
                input_id: microphone_id,
                output_id: speaker_id,
                processing: VoiceProcessingSettings::default(),
            },
            VideoSettings {
                camera_enabled: camera_on,
                camera_id: selected_camera.clone(),
                auto_framing: camera_effects.is_some_and(|effects| effects.auto_framing),
                adjust_brightness: camera_effects.is_some_and(|effects| effects.adjust_brightness),
                soft_focus_strength: camera_effects
                    .filter(|effects| effects.soft_focus)
                    .map(|effects| effects.soft_focus_strength),
                background_blur,
                background_image: selected_background.image.clone(),
            },
            camera_frames,
        )
        .await;
        let meeting = match meeting {
            Ok(meeting) => meeting,
            Err(error) => {
                if let Some(stopped) = handoff_stopped {
                    let _ = tokio::task::spawn_blocking(move || stopped.recv()).await;
                    let _ = self
                        .start_preview(window.clone(), selected_camera.clone())
                        .await;
                }
                return Err(error);
            }
        };
        let generation = uuid::Uuid::new_v4().to_string();
        let (commands, control_rx) = tokio::sync::mpsc::unbounded_channel();
        let organizer = Arc::new(AtomicBool::new(false));
        *active = Some(ActiveCall {
            generation: generation.clone(),
            commands,
            organizer: organizer.clone(),
            window: window.clone(),
        });
        drop(active);

        let _ = window.emit(
            "meeting-call-update",
            json!({
                "type":"devices",
                "inputs":audio_devices.iter().filter(|device| device.kind == "audioinput").map(|device| json!({"id":device.id,"name":device.name})).collect::<Vec<_>>(),
                "outputs":audio_devices.iter().filter(|device| device.kind == "audiooutput").map(|device| json!({"id":device.id,"name":device.name})).collect::<Vec<_>>(),
            }),
        );
        let _ = window.emit(
            "meeting-call-update",
            json!({
                "type":"selectedDevices",
                "input":selected_input.as_deref().unwrap_or("system-default"),
                "output":selected_output.as_deref().unwrap_or("system-default"),
            }),
        );
        if let Ok(cameras) = self.cameras() {
            let _ = window.emit(
                "meeting-call-update",
                json!({"type":"cameras","items":cameras.into_iter().map(|camera| json!({"id":camera.id,"name":camera.name})).collect::<Vec<_>>()}),
            );
        }
        let _ = window.emit(
            "meeting-call-update",
            json!({"type":"camera","enabled":camera_on,"frameReady":camera_on && handoff_frame_ready}),
        );

        let manager = self.clone();
        tauri::async_runtime::spawn(async move {
            let _ = window.emit(
                "meeting-call-update",
                json!({"type":"state","value":"connecting"}),
            );
            run_rtc_meeting(manager, generation, window, meeting, control_rx, organizer).await;
        });
        Ok(())
    }

    pub async fn set_microphone(&self, enabled: bool) -> Result<(), AppError> {
        self.request(|reply| MeetingControl::Microphone(enabled, reply))
            .await
    }

    pub async fn set_camera(&self, enabled: bool) -> Result<(), AppError> {
        self.request(|reply| MeetingControl::Camera(enabled, None, reply))
            .await
    }

    pub async fn select_audio_device(&self, kind: &str, id: &str) -> Result<(), AppError> {
        match kind {
            "input" | "output" => {
                let kind = kind.to_owned();
                let id = id.to_owned();
                self.request(|reply| MeetingControl::AudioDevice(kind, id, reply))
                    .await
            }
            _ => Err(AppError::new(
                "meeting_device_kind",
                "Tipo de dispositivo inválido.",
            )),
        }
    }

    pub async fn select_camera(&self, id: &str) -> Result<(), AppError> {
        let id = id.to_owned();
        self.request(|reply| MeetingControl::SelectCamera(id, reply))
            .await
    }

    pub async fn set_mic_processing(
        &self,
        noise_suppression: &str,
        music_mode: bool,
    ) -> Result<(), AppError> {
        let noise_suppression = NoiseSuppression::from_key(noise_suppression).ok_or_else(|| {
            AppError::new("meeting_mic_setting", "Configuração de áudio inválida.")
        })?;
        let settings = VoiceProcessingSettings {
            noise_suppression,
            music_mode,
        };
        self.request(|reply| MeetingControl::MicProcessing(settings, reply))
            .await
    }

    pub async fn set_camera_effects(&self, effects: MeetingCameraEffects) -> Result<(), AppError> {
        self.request(|reply| MeetingControl::CameraEffects(effects, reply))
            .await
    }

    pub async fn set_background(
        &self,
        session: Option<&Session>,
        choice: Option<&str>,
        image_path: Option<&str>,
    ) -> Result<(), AppError> {
        let background = self.resolve_background(session, choice, image_path).await?;
        let enabled =
            matches!(background.choice, BackgroundChoice::Blur) || background.image.is_some();
        *self.preview_background.lock().await = background;
        if self.active.lock().await.is_some() {
            let image = self.preview_background.lock().await.image.clone();
            self.request(|reply| MeetingControl::BackgroundImage(image, reply))
                .await?;
            self.request(|reply| MeetingControl::BackgroundBlur(enabled, reply))
                .await?;
            Ok(())
        } else {
            Ok(())
        }
    }

    pub async fn set_captions(&self, enabled: bool) -> Result<(), AppError> {
        self.request(|reply| MeetingControl::Captions(enabled, reply))
            .await
    }

    pub async fn set_hand(&self, raised: bool) -> Result<(), AppError> {
        self.request(|reply| MeetingControl::RaiseHand(raised, reply))
            .await
    }

    pub async fn set_recording(&self, enabled: bool, title: String) -> Result<(), AppError> {
        self.request(|reply| MeetingControl::Recording(enabled, title, reply))
            .await
    }

    pub async fn consent_to_recording(&self) -> Result<(), AppError> {
        self.request(MeetingControl::Consent).await
    }

    pub async fn end_meeting(&self) -> Result<(), AppError> {
        let guard = self.active.lock().await;
        let Some(active) = guard.as_ref() else {
            return Err(AppError::new(
                "meeting_inactive",
                "Não há uma reunião ativa.",
            ));
        };
        if !active.organizer.load(Ordering::Acquire) {
            return Err(AppError::new(
                "meeting_end_not_organizer",
                "Somente quem organiza a reunião pode encerrá-la para todos.",
            ));
        }
        drop(guard);
        self.request(MeetingControl::EndMeeting).await
    }

    pub async fn prepare_screen_share(&self) -> Result<(), AppError> {
        let sources = MediaEngine::for_host()
            .realtime_video_io()
            .discover_screen_sources()
            .map_err(|error| AppError::new("meeting_share_sources", error.to_string()))?;
        let guard = self.active.lock().await;
        let Some(active) = guard.as_ref() else {
            return Err(AppError::new(
                "meeting_inactive",
                "Não há uma reunião ativa.",
            ));
        };
        let share_sources = sources
            .into_iter()
            .filter(|source| source.available)
            .map(|source| json!({
                "id": source.id,
                "kind": if source.kind == VideoSourceKind::Display { "screen" } else { "window" },
                "title": source.name,
            }))
            .collect::<Vec<_>>();
        let _ = active.window.emit(
            "meeting-call-update",
            json!({"type":"shareSources","sources":share_sources}),
        );
        Ok(())
    }

    pub async fn start_share_source(
        &self,
        id: &str,
        kind: &str,
        _title: String,
        share_sound: bool,
    ) -> Result<(), AppError> {
        let requested_kind = share_source_kind(kind)?;
        let source = MediaEngine::for_host()
            .realtime_video_io()
            .discover_screen_sources()
            .map_err(|error| AppError::new("meeting_share_sources", error.to_string()))?
            .into_iter()
            .find(|source| source.available && source.id == id)
            .ok_or_else(|| {
                AppError::new(
                    "meeting_share_source_missing",
                    "A origem selecionada não está mais disponível.",
                )
            })?;
        if source.kind != requested_kind {
            return Err(AppError::new(
                "meeting_share_source_kind",
                "A origem selecionada mudou. Atualize a lista de origens.",
            ));
        }
        let source_id = match source.kind {
            VideoSourceKind::Display => {
                VideoSourceId::Display(source.id.parse().map_err(|_| {
                    AppError::new("meeting_share_source_id", "ID de monitor inválido.")
                })?)
            }
            VideoSourceKind::Window => {
                VideoSourceId::Window(source.id.parse().map_err(|_| {
                    AppError::new("meeting_share_source_id", "ID de janela inválido.")
                })?)
            }
            VideoSourceKind::Camera => {
                return Err(AppError::new(
                    "meeting_share_source_kind",
                    "A origem selecionada não é compartilhável.",
                ));
            }
        };
        self.request(|reply| MeetingControl::Share(source_id, share_sound, reply))
            .await
    }

    pub async fn stop_screen_share(&self) -> Result<(), AppError> {
        self.request(MeetingControl::StopShare).await
    }

    pub async fn send_reaction(&self, name: &str) -> Result<(), AppError> {
        let reaction = Reaction::from_name(name)
            .filter(|reaction| {
                matches!(
                    reaction,
                    Reaction::Like
                        | Reaction::Heart
                        | Reaction::Applause
                        | Reaction::Laugh
                        | Reaction::Surprised
                )
            })
            .ok_or_else(|| AppError::new("meeting_reaction", "Reação não disponível."))?;
        let _ = reaction;
        let name = name.to_owned();
        self.request(|reply| MeetingControl::Reaction(name, reply))
            .await
    }

    pub async fn invite_participants(
        &self,
        people: Vec<crate::domain::user::DirectoryPerson>,
    ) -> Result<(), AppError> {
        if people.is_empty() || people.len() > 20 {
            return Err(AppError::new(
                "meeting_invite_people",
                "Selecione de 1 a 20 pessoas para convidar.",
            ));
        }
        let mut callees = Vec::with_capacity(people.len());
        for person in people {
            let id = uuid::Uuid::parse_str(person.id.trim()).map_err(|_| {
                AppError::new(
                    "meeting_invite_person",
                    "A pessoa selecionada não tem um ID válido.",
                )
            })?;
            let display_name = person.display_name.as_deref().unwrap_or_default().trim();
            if display_name.is_empty() || display_name.chars().count() > 200 {
                return Err(AppError::new(
                    "meeting_invite_person",
                    "A pessoa selecionada não tem um nome válido.",
                ));
            }
            callees.push(Callee {
                mri: format!("8:orgid:{id}"),
                display_name: display_name.to_string(),
            });
        }
        self.request(|reply| MeetingControl::Invite(callees, reply))
            .await
    }

    pub fn frame(&self, key: &str, since: Option<u64>) -> FrameRead {
        let Ok(frames) = self.frames.lock() else {
            return FrameRead::Missing;
        };
        let Some(frame) = frames.get(key) else {
            return FrameRead::Missing;
        };
        if since == Some(frame.revision) {
            return FrameRead::Unchanged(frame.revision);
        }
        match &frame.pixels {
            StoredPixels::Bgra(picture) => FrameRead::UpdatedBgra(
                frame.revision,
                picture.width,
                picture.height,
                picture.pixels.clone(),
            ),
            StoredPixels::I420(picture) => FrameRead::UpdatedI420(
                frame.revision,
                picture.width,
                picture.height,
                picture.chroma_width,
                picture.chroma_height,
                picture.pixels.clone(),
            ),
        }
    }

    fn store_preview_frame(
        &self,
        key: &str,
        frame: superiorteams_media_engine::VideoPreviewFrame,
    ) -> Option<u64> {
        let pixels = match frame.format {
            superiorteams_media_engine::VideoPreviewPixelFormat::Bgra8 => {
                StoredPixels::Bgra(Arc::new(BgraVideoFrame {
                    width: frame.width,
                    height: frame.height,
                    pixels: frame.pixels,
                }))
            }
            superiorteams_media_engine::VideoPreviewPixelFormat::I420 => {
                StoredPixels::I420(Arc::new(Yuv420Frame {
                    width: frame.width,
                    height: frame.height,
                    chroma_width: frame.chroma_width,
                    chroma_height: frame.chroma_height,
                    pixels: frame.pixels,
                }))
            }
        };
        let mut frames = self.frames.lock().ok()?;
        if frames.len() >= 8
            && !frames.contains_key(key)
            && let Some(oldest) = frames.keys().next().cloned()
        {
            frames.remove(&oldest);
        }
        let revision = self.next_frame_revision.fetch_add(1, Ordering::Relaxed) + 1;
        frames.insert(key.to_owned(), StoredFrame { revision, pixels });
        Some(revision)
    }

    pub async fn leave(&self) -> Result<(), AppError> {
        self.request(MeetingControl::Leave).await?;
        if let Ok(mut frames) = self.frames.lock() {
            frames.clear();
        }
        Ok(())
    }

    async fn request(
        &self,
        build: impl FnOnce(oneshot::Sender<Result<(), AppError>>) -> MeetingControl,
    ) -> Result<(), AppError> {
        let guard = self.active.lock().await;
        let Some(active) = guard.as_ref() else {
            return Err(AppError::new(
                "meeting_inactive",
                "Não há uma reunião ativa.",
            ));
        };
        let (reply, response) = oneshot::channel();
        active
            .commands
            .send(build(reply))
            .map_err(|_| AppError::new("meeting_control", "A chamada não está mais disponível."))?;
        drop(guard);
        response
            .await
            .map_err(|_| AppError::new("meeting_control", "A chamada foi encerrada."))?
    }

    async fn finish_generation(&self, generation: &str) {
        let active = {
            let mut state = self.active.lock().await;
            if state
                .as_ref()
                .is_some_and(|active| active.generation == generation)
            {
                state.take()
            } else {
                None
            }
        };
        if active.is_some() {
            if let Ok(mut frames) = self.frames.lock() {
                frames.clear();
            }
        }
    }
}

async fn run_rtc_meeting(
    manager: MeetingCallManager,
    generation: String,
    window: WebviewWindow,
    mut meeting: RtcMeeting,
    mut controls: tokio::sync::mpsc::UnboundedReceiver<MeetingControl>,
    organizer: Arc<AtomicBool>,
) {
    enum Selection {
        Event(Result<MeetingEvent, AppError>),
        Control(Option<MeetingControl>),
    }

    let own_mri = meeting.signaling.participant.mri.clone();
    let mut roster = Roster::default();
    if let Some(snapshot) = meeting.conversation.roster.as_ref() {
        roster.apply_snapshot(snapshot);
    }
    let mut pending_captions = false;
    let mut pending_recording: Option<String> = None;
    let mut recording_status = RecordingStatus::default();
    let mut leave = false;
    loop {
        let selected = tokio::select! {
            event = meeting.next_event() => Selection::Event(event),
            control = controls.recv() => Selection::Control(control),
        };
        match selected {
            Selection::Event(Ok(MeetingEvent::Transport(event))) => match event {
                crate::meeting_rtc::Event::Connection(state) => {
                    let value = match state {
                        crate::meeting_rtc::ConnectionState::Connecting => "connecting",
                        crate::meeting_rtc::ConnectionState::Connected => "connected",
                        crate::meeting_rtc::ConnectionState::Disconnected => "reconnecting",
                        crate::meeting_rtc::ConnectionState::Failed => "failed",
                        crate::meeting_rtc::ConnectionState::Closed => "ended",
                    };
                    emit(&window, json!({"type":"state","value":value}));
                    if value == "failed" || value == "ended" {
                        break;
                    }
                }
                crate::meeting_rtc::Event::ChannelData { payload, .. } => {
                    for caption in
                        superiorteams_teams_signaling::captions::parse_caption_message(&payload)
                    {
                        let name = if caption.display_name.is_empty() {
                            roster.name_of(&caption.user_id).unwrap_or_default()
                        } else {
                            caption.display_name.as_str()
                        };
                        emit(
                            &window,
                            json!({"type":"caption","id":caption.id,"name":name,"text":caption.text,"final":caption.is_final}),
                        );
                    }
                }
                _ => {}
            },
            Selection::Event(Ok(MeetingEvent::Signaling(event))) => match &event {
                CallEvent::RosterUpdate(update) => {
                    roster.apply(update);
                    update_organizer(&roster, &own_mri, &organizer);
                    emit_roster(&window, &roster, &own_mri);
                    let api_context = api_context(&meeting);
                    activate_pending_bots(
                        &api_context,
                        &roster,
                        &own_mri,
                        &window,
                        &mut pending_captions,
                        &mut pending_recording,
                    )
                    .await;
                }
                CallEvent::ConversationUpdate(update) => {
                    roster.apply(update);
                    update_organizer(&roster, &own_mri, &organizer);
                    emit_roster(&window, &roster, &own_mri);
                    let change = recording_status.apply(update);
                    if let Some(active) = change.recording {
                        emit(&window, json!({"type":"recording","active":active}));
                        emit(&window, json!({"type":"recordingPending","active":false}));
                    }
                    if let Some(active) = change.transcription {
                        emit(&window, json!({"type":"transcribing","active":active}));
                    }
                    if let Some(required) = change.consent_required {
                        emit(
                            &window,
                            json!({"type":"recordingConsent","required":required}),
                        );
                    }
                }
                CallEvent::Reactions(reactions) => {
                    for reaction in reactions {
                        emit(
                            &window,
                            json!({"type":"reaction","participant":reaction.mri,"value":reaction.reaction.name()}),
                        );
                    }
                }
                CallEvent::ContentShareUpdate(_) => {
                    emit(&window, json!({"type":"screenShare","active":true}));
                }
                CallEvent::ContentShareEnd(_) => {
                    emit(&window, json!({"type":"screenShare","active":false}));
                }
                CallEvent::Rejection(body) => {
                    emit(
                        &window,
                        json!({"type":"state","value":"failed","detail":body.to_string()}),
                    );
                    break;
                }
                CallEvent::End(end) => {
                    emit(
                        &window,
                        json!({"type":"state","value":"ended","detail":end.phrase}),
                    );
                    break;
                }
                CallEvent::ConversationEnd(_) => {
                    emit(&window, json!({"type":"state","value":"ended"}));
                    break;
                }
                _ => {
                    emit(&window, json!({"type":"activity","detail":event.name()}));
                }
            },
            Selection::Event(Ok(MeetingEvent::Microphone(enabled))) => {
                emit(&window, json!({"type":"microphone","enabled":enabled}));
            }
            Selection::Event(Ok(MeetingEvent::Level(level))) => {
                emit(&window, json!({"type":"levels","local":level,"remote":0.0}));
            }
            Selection::Event(Ok(MeetingEvent::Preview { source, frame })) => {
                let key = match source {
                    VideoSourceKind::Camera => "local-camera",
                    VideoSourceKind::Display | VideoSourceKind::Window => "local-screen",
                };
                let revision = manager.store_preview_frame(key, frame);
                if let Some(revision) = revision {
                    let _ = window.emit(
                        "meeting-video-update",
                        json!({"type":"frame","key":key,"revision":revision}),
                    );
                }
            }
            Selection::Event(Ok(MeetingEvent::RemotePreview { source_id, frame })) => {
                let key = roster
                    .video_candidates(&own_mri)
                    .into_iter()
                    .find(|(_, candidate)| *candidate == source_id)
                    .map(|(mri, _)| format!("person:{mri}"))
                    .or_else(|| {
                        roster
                            .screen_share(&own_mri)
                            .filter(|(_, candidate)| *candidate == source_id)
                            .map(|_| "screen".to_owned())
                    });
                if let Some(key) = key {
                    if let Some(revision) = manager.store_preview_frame(&key, frame) {
                        let _ = window.emit(
                            "meeting-video-update",
                            json!({"type":"frame","key":key,"revision":revision}),
                        );
                    }
                }
            }
            Selection::Event(Ok(MeetingEvent::RemoteTrackClosed { source_id })) => {
                let key = roster
                    .video_candidates(&own_mri)
                    .into_iter()
                    .find(|(_, candidate)| *candidate == source_id)
                    .map(|(mri, _)| format!("person:{mri}"))
                    .or_else(|| {
                        roster
                            .screen_share(&own_mri)
                            .filter(|(_, candidate)| *candidate == source_id)
                            .map(|_| "screen".to_owned())
                    });
                if let Some(key) = key {
                    if let Ok(mut frames) = manager.frames.lock() {
                        frames.remove(&key);
                    }
                    let _ =
                        window.emit("meeting-video-update", json!({"type":"stopped","key":key}));
                }
            }
            Selection::Event(Ok(MeetingEvent::MediaFailure { code, detail })) => {
                emit(
                    &window,
                    json!({"type":"notice","code":code,"message":detail}),
                );
            }
            Selection::Event(Err(error)) => {
                emit(
                    &window,
                    json!({"type":"state","value":"failed","detail":error.to_string()}),
                );
                break;
            }
            Selection::Control(Some(control)) => {
                leave = handle_control(
                    control,
                    &mut meeting,
                    &mut roster,
                    &own_mri,
                    &window,
                    &mut pending_captions,
                    &mut pending_recording,
                )
                .await;
                if leave {
                    break;
                }
            }
            Selection::Control(None) => break,
        }
    }
    meeting.close().await;
    if leave {
        emit(&window, json!({"type":"state","value":"ended"}));
    }
    manager.finish_generation(&generation).await;
}

async fn handle_control(
    control: MeetingControl,
    meeting: &mut RtcMeeting,
    roster: &mut Roster,
    own_mri: &str,
    window: &WebviewWindow,
    pending_captions: &mut bool,
    pending_recording: &mut Option<String>,
) -> bool {
    let context = api_context(meeting);
    match control {
        MeetingControl::Microphone(enabled, reply) => {
            meeting.set_microphone(enabled);
            let result = context
                .api
                .update_endpoint_state(&context.conversation, &context.participant, !enabled)
                .await
                .map_err(|error| AppError::new("meeting_microphone", error.to_string()));
            if result.is_ok() && !enabled {
                emit(window, json!({"type":"microphone","enabled":false}));
            }
            let _ = reply.send(result);
        }
        MeetingControl::MicProcessing(settings, reply) => {
            meeting.update_voice(|voice| voice.processing = settings);
            let _ = reply.send(Ok(()));
        }
        MeetingControl::CameraEffects(effects, reply) => {
            meeting.set_camera_processing(
                effects.auto_framing,
                effects.adjust_brightness,
                effects.soft_focus.then_some(effects.soft_focus_strength),
            );
            let _ = reply.send(Ok(()));
        }
        MeetingControl::BackgroundBlur(enabled, reply) => {
            meeting.set_background_blur(enabled);
            let _ = reply.send(Ok(()));
        }
        MeetingControl::BackgroundImage(image, reply) => {
            meeting.set_background_image(image);
            let _ = reply.send(Ok(()));
        }
        MeetingControl::Camera(enabled, camera_id, reply) => {
            let result = meeting.set_camera(enabled, camera_id.as_deref()).await;
            if result.is_ok() {
                emit(window, json!({"type":"camera","enabled":enabled}));
            }
            let _ = reply.send(result);
        }
        MeetingControl::AudioDevice(kind, id, reply) => {
            let result = meeting.select_audio_device(&kind, &id);
            if result.is_ok() {
                let settings = meeting.voice_settings();
                emit(
                    window,
                    json!({"type":"selectedDevices","input":settings.input_id.as_deref().unwrap_or("system-default"),"output":settings.output_id.as_deref().unwrap_or("system-default")}),
                );
            }
            let _ = reply.send(result);
        }
        MeetingControl::SelectCamera(id, reply) => {
            let result = meeting.set_camera(true, Some(&id)).await;
            if result.is_ok() {
                emit(window, json!({"type":"camera","enabled":true}));
            }
            let _ = reply.send(result);
        }
        MeetingControl::Share(source, share_sound, reply) => {
            let result = meeting.start_screen_share(source, share_sound).await;
            if result.is_ok() {
                emit(window, json!({"type":"localScreenShare","active":true}));
            }
            let _ = reply.send(result);
        }
        MeetingControl::StopShare(reply) => {
            meeting.stop_screen_share().await;
            emit(window, json!({"type":"localScreenShare","active":false}));
            let _ = reply.send(Ok(()));
        }
        MeetingControl::RaiseHand(raised, reply) => {
            let api = &context.api;
            let result = if raised {
                api.raise_hand(&context.conversation, &context.participant)
                    .await
                    .map(|_| ())
            } else if let Some(hand) = roster.hand_of(own_mri) {
                api.lower_hands(
                    &context.conversation,
                    &context.participant,
                    &[hand.state_id.clone()],
                )
                .await
            } else {
                Ok(())
            }
            .map_err(|error| AppError::new("meeting_hand", error.to_string()));
            if result.is_ok() {
                emit(window, json!({"type":"ownHand","raised":raised}));
            }
            let _ = reply.send(result);
        }
        MeetingControl::Reaction(name, reply) => {
            let result = Reaction::from_name(&name)
                .filter(|reaction| Reaction::ALL.contains(reaction))
                .ok_or_else(|| AppError::new("meeting_reaction", "Reação não disponível."));
            let result = match result {
                Ok(reaction) => context
                    .api
                    .send_reaction(&context.conversation, &context.participant, reaction)
                    .await
                    .map_err(|error| AppError::new("meeting_reaction", error.to_string())),
                Err(error) => Err(error),
            };
            let _ = reply.send(result);
        }
        MeetingControl::Invite(callees, reply) => {
            let result = context
                .api
                .add_participants(
                    &context.conversation,
                    &context.participant,
                    &callees,
                    None,
                    Some(&context.target),
                    &context.links,
                )
                .await
                .map(|_| ())
                .map_err(|error| AppError::new("meeting_invite", error.to_string()));
            emit(
                window,
                json!({"type":"organizer","action":"invite","success":result.is_ok()}),
            );
            let _ = reply.send(result);
        }
        MeetingControl::Captions(enabled, reply) => {
            let result = set_captions(&context, roster, pending_captions, enabled, window).await;
            let _ = reply.send(result);
        }
        MeetingControl::Recording(enabled, title, reply) => {
            let result =
                set_recording(&context, roster, pending_recording, enabled, title, window).await;
            let _ = reply.send(result);
        }
        MeetingControl::Consent(reply) => {
            let result = context
                .api
                .consent_to_recording(&context.conversation, &context.participant, Consent::Give)
                .await
                .map(|_| ())
                .map_err(|error| AppError::new("meeting_recording_consent", error.to_string()));
            let _ = reply.send(result);
        }
        MeetingControl::EndMeeting(reply) => {
            let result = context
                .api
                .end_for_all(&context.conversation, &context.participant)
                .await
                .map_err(|error| AppError::new("meeting_end", error.to_string()));
            let _ = reply.send(result);
        }
        MeetingControl::Leave(reply) => {
            let _ = reply.send(Ok(()));
            return true;
        }
    }
    false
}

async fn set_captions(
    context: &MeetingApiContext,
    roster: &Roster,
    pending: &mut bool,
    enabled: bool,
    window: &WebviewWindow,
) -> Result<(), AppError> {
    if enabled {
        if let Some(url) = roster
            .caption_bot()
            .and_then(|bot| bot.command_url.as_deref())
        {
            context
                .api
                .caption_command(url, BotAction::Start, &context.participant)
                .await
                .map_err(|error| AppError::new("meeting_captions", error.to_string()))?;
            let _ = context
                .api
                .set_caption_preference(&context.conversation, &context.participant, true)
                .await;
            emit(window, json!({"type":"captions","state":"on"}));
        } else {
            context
                .api
                .add_caption_bot(
                    &context.conversation,
                    &context.participant,
                    &context.target.thread_id,
                    &context.links,
                    context.conversation.chat_thread.is_none(),
                )
                .await
                .map_err(|error| AppError::new("meeting_captions", error.to_string()))?;
            *pending = true;
            emit(window, json!({"type":"captions","state":"starting"}));
        }
    } else {
        if let Some(url) = roster
            .caption_bot()
            .and_then(|bot| bot.command_url.as_deref())
        {
            context
                .api
                .caption_command(url, BotAction::Stop, &context.participant)
                .await
                .map_err(|error| AppError::new("meeting_captions", error.to_string()))?;
        }
        let _ = context
            .api
            .set_caption_preference(&context.conversation, &context.participant, false)
            .await;
        *pending = false;
        emit(window, json!({"type":"captions","state":"off"}));
    }
    Ok(())
}

async fn set_recording(
    context: &MeetingApiContext,
    roster: &Roster,
    pending: &mut Option<String>,
    enabled: bool,
    title: String,
    window: &WebviewWindow,
) -> Result<(), AppError> {
    if enabled {
        if let Some(url) = roster
            .caption_bot()
            .and_then(|bot| bot.command_url.as_deref())
        {
            context
                .api
                .recording_command(
                    url,
                    RecordingCommand::Start(RecordingKind::Video),
                    &context.participant,
                    &title,
                )
                .await
                .map_err(|error| AppError::new("meeting_recording", error.to_string()))?;
            emit(window, json!({"type":"recordingPending","active":true}));
        } else {
            context
                .api
                .add_caption_bot(
                    &context.conversation,
                    &context.participant,
                    &context.target.thread_id,
                    &context.links,
                    context.conversation.chat_thread.is_none(),
                )
                .await
                .map_err(|error| AppError::new("meeting_recording", error.to_string()))?;
            *pending = Some(title);
            emit(window, json!({"type":"recordingPending","active":true}));
        }
    } else if let Some(url) = roster
        .caption_bot()
        .and_then(|bot| bot.command_url.as_deref())
    {
        context
            .api
            .recording_command(
                url,
                RecordingCommand::Stop(StopScope::Both),
                &context.participant,
                &title,
            )
            .await
            .map_err(|error| AppError::new("meeting_recording", error.to_string()))?;
    }
    Ok(())
}

async fn activate_pending_bots(
    context: &MeetingApiContext,
    roster: &Roster,
    _own_mri: &str,
    window: &WebviewWindow,
    captions_pending: &mut bool,
    recording_pending: &mut Option<String>,
) {
    let Some(url) = roster
        .caption_bot()
        .and_then(|bot| bot.command_url.as_deref())
    else {
        return;
    };
    if *captions_pending
        && context
            .api
            .caption_command(url, BotAction::Start, &context.participant)
            .await
            .is_ok()
    {
        let _ = context
            .api
            .set_caption_preference(&context.conversation, &context.participant, true)
            .await;
        *captions_pending = false;
        emit(window, json!({"type":"captions","state":"on"}));
    }
    if let Some(title) = recording_pending.as_deref()
        && context
            .api
            .recording_command(
                url,
                RecordingCommand::Start(RecordingKind::Video),
                &context.participant,
                title,
            )
            .await
            .is_ok()
    {
        *recording_pending = None;
    }
}

fn emit(window: &WebviewWindow, payload: Value) {
    let _ = window.emit("meeting-call-update", payload);
}

fn api_context(meeting: &RtcMeeting) -> MeetingApiContext {
    MeetingApiContext {
        api: meeting.signaling.api.clone(),
        conversation: meeting.conversation.clone(),
        participant: meeting.signaling.participant.clone(),
        target: meeting.target.clone(),
        links: meeting.signaling.links.clone(),
    }
}

fn update_organizer(roster: &Roster, own_mri: &str, organizer: &AtomicBool) {
    organizer.store(roster.is_organizer(own_mri), Ordering::Release);
}

fn emit_roster(window: &WebviewWindow, roster: &Roster, own_mri: &str) {
    let entries = roster.entries();
    let participants = entries
        .iter()
        .filter(|person| person.mri != own_mri)
        .map(|person| {
            json!({
                "id": person.mri,
                "name": person.display_name,
                "hasVideo": person.has_video,
                "sharing": person.sharing,
                "muted": person.muted,
                "inLobby": person.in_lobby,
                "organizer": person.organizer,
                "handRaised": person.hand.is_some(),
            })
        })
        .collect::<Vec<_>>();
    emit(
        window,
        json!({
            "type":"roster",
            "count":entries.len(),
            "isOrganizer":roster.is_organizer(own_mri),
            "participants":participants,
        }),
    );
    emit(
        window,
        json!({"type":"ownHand","raised":roster.hand_of(own_mri).is_some()}),
    );
}

fn same_device_name(native_name: &str, requested_name: &str) -> bool {
    native_name
        .trim()
        .eq_ignore_ascii_case(requested_name.trim())
}

fn resolve_meeting_audio_device(
    devices: &[MeetingAudioDeviceOption],
    kind: &str,
    device_id: Option<&str>,
    device_label: Option<&str>,
) -> Option<String> {
    devices
        .iter()
        .filter(|device| device.kind == kind)
        .find(|device| device_id == Some(device.id.as_str()))
        .or_else(|| {
            devices
                .iter()
                .filter(|device| device.kind == kind)
                .find(|device| {
                    device_label.is_some_and(|label| same_device_name(&device.name, label))
                })
        })
        .map(|device| device.id.clone())
}

fn share_source_kind(kind: &str) -> Result<VideoSourceKind, AppError> {
    match kind {
        "screen" => Ok(VideoSourceKind::Display),
        "window" => Ok(VideoSourceKind::Window),
        _ => Err(AppError::new(
            "meeting_share_kind",
            "Tipo de compartilhamento inválido.",
        )),
    }
}
