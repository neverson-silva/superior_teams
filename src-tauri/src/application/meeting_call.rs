use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use calling::{
    BackgroundCache, BackgroundChoice, BackgroundPicture, CallCommand, CallEngine, CallSpec,
    CallState, CallUpdate, Callee, CameraCaptureStats, EngineConfig, MuteCommand, Reaction,
    TileDetail, VideoKey, VideoPicture, VideoWant,
    breakout::target_from_join_url,
    control::CallHandle,
    screen::{ShareKind, SharePicker, ShareSource, current_share_picker},
};
use libwebrtc::video_frame::VideoBuffer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use session::Session;
use tauri::{Emitter, WebviewWindow};
use tokio::sync::{Mutex, mpsc::UnboundedSender, oneshot};

use crate::errors::AppError;

struct ActiveCall {
    generation: String,
    engine: CallEngine,
    commands: UnboundedSender<CallCommand>,
    organizer: Arc<AtomicBool>,
}

struct StoredFrame {
    revision: u64,
    pixels: StoredPixels,
}

enum StoredPixels {
    Bgra(Arc<VideoPicture>),
    I420(Arc<Yuv420Frame>),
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

impl MeetingCameraEffects {
    fn to_engine(self) -> calling::CameraEffects {
        calling::CameraEffects {
            auto_framing: self.auto_framing,
            adjust_brightness: self.adjust_brightness,
            soft_focus: self.soft_focus,
            soft_focus_strength: self.soft_focus_strength.min(100),
            ..calling::CameraEffects::default()
        }
    }
}

#[derive(Clone)]
struct ResolvedBackground {
    choice: BackgroundChoice,
    picture: Option<Arc<BackgroundPicture>>,
}

impl ResolvedBackground {
    fn apply(&self, settings: &calling::blur::BlurSettings) {
        settings.set_picture(self.picture.clone());
        settings.set_enabled(!matches!(self.choice, BackgroundChoice::None));
    }
}

struct ActivePreview {
    generation: u64,
    _capture: calling::capture::Capture,
    settings: Arc<calling::blur::BlurSettings>,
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
    preview_background_revision: Arc<AtomicU64>,
    next_preview_generation: Arc<AtomicU64>,
    preview_mask_warmup: Arc<AtomicBool>,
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
                picture: None,
            })),
            preview_effects: Arc::new(Mutex::new(MeetingCameraEffects::default())),
            preview_background_revision: Arc::new(AtomicU64::new(0)),
            next_preview_generation: Arc::new(AtomicU64::new(0)),
            preview_mask_warmup: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cameras(&self) -> Vec<MeetingCameraOption> {
        calling::camera::list_cameras()
            .into_iter()
            .map(|camera| MeetingCameraOption {
                is_default: camera.key == "0",
                id: camera.key,
                name: camera.name,
            })
            .collect()
    }

    pub fn audio_devices(&self) -> Vec<MeetingAudioDeviceOption> {
        let calling::devices::DeviceLists { inputs, outputs } =
            calling::devices::list_devices(&calling::devices::shared_factory());
        let default_input = calling::devices::resolve_index(
            &inputs,
            &calling::devices::DeviceChoice::SystemDefault,
            calling::devices::system_default_id(calling::devices::Flow::Capture).as_deref(),
        );
        let default_output = calling::devices::resolve_index(
            &outputs,
            &calling::devices::DeviceChoice::SystemDefault,
            calling::devices::system_default_id(calling::devices::Flow::Render).as_deref(),
        );
        inputs
            .into_iter()
            .map(|device| MeetingAudioDeviceOption {
                id: device.key(),
                name: device.name,
                kind: "audioinput".to_owned(),
                is_default: default_input == Some(device.index),
            })
            .chain(outputs.into_iter().map(|device| MeetingAudioDeviceOption {
                id: device.key(),
                name: device.name,
                kind: "audiooutput".to_owned(),
                is_default: default_output == Some(device.index),
            }))
            .collect()
    }

    /// Queries only the existing roster before join. This temporary signaling
    /// engine does not negotiate audio/video and is stopped after the snapshot.
    pub async fn prejoin_participants(
        &self,
        session: Session,
        join_url: String,
        meeting_data: Option<Value>,
    ) -> Result<Vec<MeetingPrejoinParticipant>, AppError> {
        let config = EngineConfig {
            ringable: false,
            trace: false,
            instance: chatsvc::InstanceNames {
                global: "__superiorTeamsMeetingRosterTrouter".into(),
                binding: "__superiorTeamsMeetingRosterRealtime".into(),
                endpoint_storage_key: "__superiorTeamsMeetingRosterEndpoint".into(),
            },
            ..EngineConfig::default()
        };
        let (engine, _events) = CallEngine::start(session.clone(), session, config)
            .await
            .map_err(|error| {
                AppError::new(
                    "meeting_roster_unavailable",
                    format!("Não foi possível consultar quem já está na reunião: {error}"),
                )
            })?;
        let result = engine
            .preview_meeting_roster(meeting_data.as_ref(), &join_url)
            .await;
        engine.stop().await;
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
        if let Some(preview) = self.preview.lock().await.as_ref() {
            resolved.apply(&preview.settings);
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
        let preview = self.preview.lock().await;
        if let Some(preview) = preview.as_ref() {
            preview.settings.set_effects(effects.to_engine());
        }
    }

    pub async fn set_preview_mask_warmup(&self, enabled: bool) {
        self.preview_mask_warmup.store(enabled, Ordering::Release);
        if let Some(preview) = self.preview.lock().await.as_ref() {
            preview.settings.set_mask_warmup(enabled);
        }
    }

    pub async fn start_preview(
        &self,
        window: WebviewWindow,
        camera_id: Option<String>,
    ) -> Result<u64, AppError> {
        let generation = self.next_preview_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.stop_preview().await;
        let settings = Arc::new(calling::blur::BlurSettings::default());
        settings.set_mask_warmup(self.preview_mask_warmup.load(Ordering::Acquire));
        let effects = *self.preview_effects.lock().await;
        let effects = MeetingCameraEffects {
            soft_focus_strength: effects.soft_focus_strength.min(100),
            ..effects
        };
        settings.set_effects(effects.to_engine());
        let choice = camera_id.filter(|id| !id.trim().is_empty()).map_or(
            calling::devices::DeviceChoice::SystemDefault,
            calling::devices::DeviceChoice::Device,
        );
        let (opened_tx, opened_rx) = oneshot::channel::<Result<String, String>>();
        let opened_tx = Arc::new(std::sync::Mutex::new(Some(opened_tx)));
        let on_opened_sender = opened_tx.clone();
        let failed_sender = opened_tx;
        let (first_frame_tx, first_frame_rx) = oneshot::channel::<()>();
        let first_frame_sender = Arc::new(std::sync::Mutex::new(Some(first_frame_tx)));
        let frame_ack_sender = first_frame_sender.clone();
        let frames = self.frames.clone();
        let frame_revision = self.next_frame_revision.clone();
        let failure_window = window.clone();
        let background_window = window.clone();
        let background_settings = settings.clone();

        let capture = calling::camera::start_camera(
            &choice,
            calling::VideoQuality::Auto,
            settings.clone(),
            CameraCaptureStats::new(),
            move |label| {
                if let Ok(mut sender) = on_opened_sender.lock() {
                    if let Some(sender) = sender.take() {
                        let _ = sender.send(Ok(label));
                    }
                }
            },
            move |i420| {
                if background_settings.take_unavailable() {
                    let _ = background_window.emit(
                        "meeting-preview-update",
                        json!({"type":"background-unavailable"}),
                    );
                }
                let width = i420.width();
                let height = i420.height();
                let chroma_width = i420.chroma_width();
                let chroma_height = i420.chroma_height();
                if width < 2 || height < 2 || chroma_width == 0 || chroma_height == 0 {
                    return;
                }
                let (stride_y, stride_u, stride_v) = i420.strides();
                let (plane_y, plane_u, plane_v) = i420.data();
                let mut pixels = Vec::with_capacity(
                    (width * height + chroma_width * chroma_height * 2) as usize,
                );
                if !append_tight_plane(&mut pixels, plane_y, stride_y, width, height)
                    || !append_tight_plane(
                        &mut pixels,
                        plane_u,
                        stride_u,
                        chroma_width,
                        chroma_height,
                    )
                    || !append_tight_plane(
                        &mut pixels,
                        plane_v,
                        stride_v,
                        chroma_width,
                        chroma_height,
                    )
                {
                    return;
                }
                let frame = Arc::new(Yuv420Frame {
                    width,
                    height,
                    chroma_width,
                    chroma_height,
                    pixels,
                });
                if let Ok(mut stored) = frames.lock() {
                    let revision = frame_revision.fetch_add(1, Ordering::Relaxed) + 1;
                    stored.insert(
                        "local-preview".into(),
                        StoredFrame {
                            revision,
                            pixels: StoredPixels::I420(frame),
                        },
                    );
                    drop(stored);
                    let _ = background_window.emit(
                        "meeting-preview-update",
                        json!({"type":"frame","revision":revision}),
                    );
                    if let Ok(mut sender) = frame_ack_sender.lock()
                        && let Some(sender) = sender.take()
                    {
                        let _ = sender.send(());
                    }
                }
            },
            move |message| {
                let sent = failed_sender
                    .lock()
                    .ok()
                    .and_then(|mut sender| sender.take())
                    .is_some_and(|sender| sender.send(Err(message.clone())).is_ok());
                if !sent {
                    let _ = failure_window.emit(
                        "meeting-preview-update",
                        json!({"type":"error","message":message}),
                    );
                }
            },
        )
        .map_err(|error| AppError::new("meeting_camera_start", error.to_string()))?;

        // Apply the latest choice atomically with publishing the active preview.
        // This closes the race where a background was selected while camera
        // startup was in flight and the new settings were lost.
        let background = self.preview_background.lock().await;
        background.apply(&settings);
        // set_preview_effects uses the same lock order. Re-read immediately
        // before publishing so changes made while the camera was opening are
        // reflected in the very first active preview frames.
        let latest_effects = self.preview_effects.lock().await;
        settings.set_effects(latest_effects.to_engine());
        settings.set_mask_warmup(self.preview_mask_warmup.load(Ordering::Acquire));
        let mut preview = self.preview.lock().await;
        *preview = Some(ActivePreview {
            generation,
            _capture: capture,
            settings,
        });
        drop(preview);
        drop(latest_effects);
        drop(background);

        match tokio::time::timeout(std::time::Duration::from_secs(15), opened_rx).await {
            Ok(Ok(Ok(_label))) => {
                match tokio::time::timeout(std::time::Duration::from_secs(15), first_frame_rx).await
                {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) | Err(_) => {
                        self.stop_preview_generation(generation).await;
                        return Err(AppError::new(
                            "meeting_camera_no_frames",
                            "A câmera abriu, mas não enviou nenhuma imagem para a prévia.",
                        ));
                    }
                }
                let _ = window.emit("meeting-preview-update", json!({"type":"ready"}));
                Ok(generation)
            }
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

    pub async fn stop_preview_generation(&self, generation: u64) {
        let removed = {
            let mut preview = self.preview.lock().await;
            let should_remove = preview
                .as_ref()
                .is_some_and(|preview| generation == 0 || preview.generation == generation);
            should_remove.then(|| preview.take()).flatten()
        };
        if removed.is_some()
            && let Ok(mut frames) = self.frames.lock()
        {
            frames.remove("local-preview");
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

        let picture = match &choice {
            BackgroundChoice::Image(path) => Some(Arc::new(
                BackgroundPicture::load(path).map_err(|error| {
                    AppError::new(
                        "meeting_background_image",
                        format!("Não foi possível abrir a imagem de fundo: {error}"),
                    )
                })?,
            )),
            BackgroundChoice::None | BackgroundChoice::Blur => None,
        };
        Ok(ResolvedBackground { choice, picture })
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
        self.stop_preview().await;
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
            .await?
            .choice;

        let config = EngineConfig {
            ringable: false,
            instance: chatsvc::InstanceNames {
                global: "__superiorTeamsMeetingTrouter".into(),
                binding: "__superiorTeamsMeetingRealtime".into(),
                endpoint_storage_key: "__superiorTeamsMeetingEndpoint".into(),
            },
            ..EngineConfig::default()
        };
        let (engine, _engine_events) = CallEngine::start(session.clone(), session, config)
            .await
            .map_err(|error| {
                AppError::new(
                    "meeting_engine",
                    format!("Não foi possível iniciar o motor de reunião: {error}"),
                )
            })?;

        let target = match meeting_data.filter(|data| data.get("meetingCode").is_some()) {
            Some(data) => match engine.resolve_meeting(&data).await {
                Ok(target) => target,
                Err(error) => {
                    engine.stop().await;
                    return Err(AppError::new(
                        "meeting_resolve",
                        format!("Não foi possível localizar esta reunião: {error}"),
                    ));
                }
            },
            None => match target_from_join_url(&join_url) {
                Some(target) => target,
                None => {
                    engine.stop().await;
                    return Err(AppError::new(
                        "meeting_link",
                        "O link desta reunião não contém os dados necessários para ingressar pelo app.",
                    ));
                }
            },
        };

        let selected_camera = camera_id.filter(|id| !id.trim().is_empty()).or_else(|| {
            camera_label
                .as_deref()
                .filter(|label| !label.trim().is_empty())
                .and_then(|label| {
                    calling::camera::list_cameras()
                        .into_iter()
                        .find(|camera| same_device_name(&camera.name, label))
                        .map(|camera| camera.key)
                })
        });
        let camera_choice = selected_camera.map_or(
            calling::devices::DeviceChoice::SystemDefault,
            calling::devices::DeviceChoice::Device,
        );
        engine.set_default_camera(camera_choice);
        let mut handle: CallHandle = if camera_on {
            engine.start_video_call(CallSpec::Meeting(target))
        } else {
            engine.start_call(CallSpec::Meeting(target))
        };
        let wants_native_audio_device = audio_mode == "computer"
            && (microphone_id
                .as_deref()
                .is_some_and(|id| !id.trim().is_empty())
                || microphone_label
                    .as_deref()
                    .is_some_and(|label| !label.trim().is_empty())
                || speaker_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty())
                || speaker_label
                    .as_deref()
                    .is_some_and(|label| !label.trim().is_empty()));
        let native_devices = if wants_native_audio_device {
            calling::devices::list_devices(&calling::devices::shared_factory())
        } else {
            calling::devices::DeviceLists::default()
        };
        if audio_mode == "computer" {
            if let Some(choice) = resolve_audio_choice(
                &native_devices.inputs,
                microphone_id.as_deref(),
                microphone_label.as_deref(),
            ) {
                let _ = handle.commands.send(CallCommand::SelectInput(choice));
            }
            if let Some(choice) = resolve_audio_choice(
                &native_devices.outputs,
                speaker_id.as_deref(),
                speaker_label.as_deref(),
            ) {
                let _ = handle.commands.send(CallCommand::SelectOutput(choice));
            }
            if microphone_on {
                let _ = handle.commands.send(CallCommand::Mute(MuteCommand::Unmute));
            } else {
                let _ = handle.commands.send(CallCommand::Mute(MuteCommand::Mute));
            }
        } else {
            let _ = handle.commands.send(CallCommand::DisableAudio);
        }
        let _ = handle
            .commands
            .send(CallCommand::SetBackground(selected_background));
        if let Some(effects) = camera_effects {
            let _ = handle
                .commands
                .send(CallCommand::SetCameraEffects(effects.to_engine()));
        }
        let generation = uuid::Uuid::new_v4().to_string();
        let _ = handle.commands.send(CallCommand::SetIncomingVideo(true));
        let organizer = Arc::new(AtomicBool::new(false));
        *active = Some(ActiveCall {
            generation: generation.clone(),
            engine: engine.clone(),
            commands: handle.commands.clone(),
            organizer: organizer.clone(),
        });
        drop(active);

        let manager = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut own_mri: Option<String> = None;
            while let Some(update) = handle.updates.recv().await {
                let ended = matches!(&update, CallUpdate::State(CallState::Ended { .. }));
                match &update {
                    CallUpdate::OwnIdentity { mri } => own_mri = Some(mri.clone()),
                    CallUpdate::Roster(roster) => {
                        let is_organizer = roster.iter().any(|person| {
                            own_mri.as_deref() == Some(person.mri.as_str()) && person.organizer
                        });
                        organizer.store(is_organizer, Ordering::Release);
                        let wants = roster
                            .iter()
                            .filter(|person| {
                                person.has_video && own_mri.as_deref() != Some(person.mri.as_str())
                            })
                            .take(3)
                            .map(|person| VideoWant {
                                mri: person.mri.clone(),
                                detail: TileDetail::Small,
                            })
                            .collect();
                        let _ = handle.commands.send(CallCommand::SetVideoWants(wants));
                    }
                    CallUpdate::VideoReady => {
                        let mut changed_frames = Vec::new();
                        {
                            let mut frames = manager.frames.lock().expect("meeting frame lock");
                            for (key, picture) in handle.video.drain() {
                                let name = video_key_name(&key);
                                if frames.len() >= 8 && !frames.contains_key(&name) {
                                    if let Some(oldest) = frames.keys().next().cloned() {
                                        frames.remove(&oldest);
                                    }
                                }
                                let revision =
                                    manager.next_frame_revision.fetch_add(1, Ordering::Relaxed) + 1;
                                frames.insert(
                                    name.clone(),
                                    StoredFrame {
                                        revision,
                                        pixels: StoredPixels::Bgra(picture),
                                    },
                                );
                                changed_frames.push((name, revision));
                            }
                        }
                        for (name, revision) in changed_frames {
                            let _ = window.emit(
                                "meeting-video-update",
                                json!({"type":"frame","key":name,"revision":revision}),
                            );
                        }
                    }
                    CallUpdate::VideoStopped(key) => {
                        let name = video_key_name(key);
                        manager
                            .frames
                            .lock()
                            .expect("meeting frame lock")
                            .remove(&name);
                        let _ = window
                            .emit("meeting-video-update", json!({"type":"stopped","key":name}));
                    }
                    CallUpdate::ShareSources(_) => {}
                    _ => {}
                }
                let payload = update_payload(&update, own_mri.as_deref());
                let _ = window.emit("meeting-call-update", payload);
                if ended {
                    break;
                }
            }
            manager.finish_generation(&generation).await;
        });
        Ok(())
    }

    pub async fn set_microphone(&self, enabled: bool) -> Result<(), AppError> {
        self.send(CallCommand::Mute(if enabled {
            MuteCommand::Unmute
        } else {
            MuteCommand::Mute
        }))
        .await
    }

    pub async fn set_camera(&self, enabled: bool) -> Result<(), AppError> {
        self.send(CallCommand::SetCamera(enabled)).await
    }

    pub async fn select_audio_device(&self, kind: &str, id: &str) -> Result<(), AppError> {
        let choice = if id == "system-default" {
            calling::DeviceChoice::SystemDefault
        } else {
            calling::DeviceChoice::Device(id.to_owned())
        };
        match kind {
            "input" => self.send(CallCommand::SelectInput(choice)).await,
            "output" => self.send(CallCommand::SelectOutput(choice)).await,
            _ => Err(AppError::new("meeting_device_kind", "Tipo de dispositivo inválido.")),
        }
    }

    pub async fn select_camera(&self, id: &str) -> Result<(), AppError> {
        let choice = if id == "system-default" {
            calling::DeviceChoice::SystemDefault
        } else {
            calling::DeviceChoice::Device(id.to_owned())
        };
        self.send(CallCommand::SelectCamera(choice)).await
    }

    pub async fn set_mic_processing(&self, noise_suppression: &str, music_mode: bool) -> Result<(), AppError> {
        let noise_suppression = calling::mic_processing::NoiseSuppression::from_key(noise_suppression)
            .ok_or_else(|| AppError::new("meeting_mic_setting", "Configuração de áudio inválida."))?;
        self.send(CallCommand::SetMicSettings(calling::mic_processing::MicSettings { noise_suppression, music_mode })).await
    }

    pub async fn set_camera_effects(&self, effects: MeetingCameraEffects) -> Result<(), AppError> {
        self.send(CallCommand::SetCameraEffects(effects.to_engine())).await
    }

    pub async fn set_background(&self, session: Option<&Session>, choice: Option<&str>, image_path: Option<&str>) -> Result<(), AppError> {
        let background = self.resolve_background(session, choice, image_path).await?;
        self.send(CallCommand::SetBackground(background.choice)).await
    }

    pub async fn set_captions(&self, enabled: bool) -> Result<(), AppError> {
        self.send(CallCommand::SetCaptions(enabled)).await
    }

    pub async fn set_hand(&self, raised: bool) -> Result<(), AppError> {
        self.send(CallCommand::SetHand(raised)).await
    }

    pub async fn set_recording(&self, enabled: bool, title: String) -> Result<(), AppError> {
        if enabled {
            self.send(CallCommand::StartRecording { kind: calling::recording::RecordingKind::Video, title }).await
        } else {
            self.send(CallCommand::StopRecording { scope: calling::recording::StopScope::Both }).await
        }
    }

    pub async fn consent_to_recording(&self) -> Result<(), AppError> {
        self.send(CallCommand::ConsentToRecording).await
    }

    pub async fn end_meeting(&self) -> Result<(), AppError> {
        let active = self.active.lock().await;
        let Some(active) = active.as_ref() else {
            return Err(AppError::new("meeting_inactive", "Não há uma reunião ativa."));
        };
        if !active.organizer.load(Ordering::Acquire) {
            return Err(AppError::new("meeting_end_not_organizer", "Somente quem organiza a reunião pode encerrá-la para todos."));
        }
        active.commands.send(CallCommand::EndMeeting)
            .map_err(|_| AppError::new("meeting_control", "A chamada não está mais disponível."))
    }

    pub async fn prepare_screen_share(&self) -> Result<bool, AppError> {
        match current_share_picker() {
            SharePicker::Portal => Ok(true),
            SharePicker::List => {
                self.send(CallCommand::RefreshShareSources).await?;
                Ok(false)
            }
        }
    }

    pub async fn start_portal_share(&self, kind: &str) -> Result<(), AppError> {
        self.send(CallCommand::StartPortalShare(share_kind(kind)?))
            .await
    }

    pub async fn start_share_source(
        &self,
        id: u64,
        kind: &str,
        title: String,
    ) -> Result<(), AppError> {
        self.send(CallCommand::StartShare(ShareSource {
            id,
            kind: share_kind(kind)?,
            title,
        }))
        .await
    }

    pub async fn stop_screen_share(&self) -> Result<(), AppError> {
        self.send(CallCommand::StopShare).await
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
        self.send(CallCommand::SendReaction(reaction)).await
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
        self.send(CallCommand::Invite {
            callees,
            group_thread: None,
        })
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
                picture.bgra.clone(),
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

    pub async fn leave(&self) -> Result<(), AppError> {
        let active = self
            .active
            .lock()
            .await
            .take()
            .ok_or_else(|| AppError::new("meeting_inactive", "Não há uma reunião ativa."))?;
        let _ = active.commands.send(CallCommand::Hangup);
        active.engine.stop().await;
        if let Ok(mut frames) = self.frames.lock() {
            frames.clear();
        }
        Ok(())
    }

    async fn send(&self, command: CallCommand) -> Result<(), AppError> {
        let active = self.active.lock().await;
        let Some(active) = active.as_ref() else {
            return Err(AppError::new(
                "meeting_inactive",
                "Não há uma reunião ativa.",
            ));
        };
        active
            .commands
            .send(command)
            .map_err(|_| AppError::new("meeting_control", "A chamada não está mais disponível."))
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
        if let Some(active) = active {
            active.engine.stop().await;
            if let Ok(mut frames) = self.frames.lock() {
                frames.clear();
            }
        }
    }
}

fn append_tight_plane(
    output: &mut Vec<u8>,
    plane: &[u8],
    stride: u32,
    width: u32,
    height: u32,
) -> bool {
    let stride = stride as usize;
    let width = width as usize;
    for row in 0..height as usize {
        let Some(start) = row.checked_mul(stride) else {
            return false;
        };
        let Some(end) = start.checked_add(width) else {
            return false;
        };
        let Some(source) = plane.get(start..end) else {
            return false;
        };
        output.extend_from_slice(source);
    }
    true
}

fn update_payload(update: &CallUpdate, own_mri: Option<&str>) -> Value {
    match update {
        CallUpdate::State(state) => json!({"type":"state","value":match state {
            CallState::Idle => "idle",
            CallState::Connecting => "connecting",
            CallState::Connected { .. } => "connected",
            CallState::Reconnecting { .. } => "reconnecting",
            CallState::Ended { .. } => "ended",
        }}),
        CallUpdate::Muted(muted) => json!({"type":"microphone","enabled":!muted}),
        CallUpdate::Levels { local, remote } => json!({"type":"levels","local":local,"remote":remote}),
        CallUpdate::Devices(devices) => json!({"type":"devices","inputs":devices.inputs.iter().map(|device| json!({"id":device.key(),"name":device.name})).collect::<Vec<_>>(),"outputs":devices.outputs.iter().map(|device| json!({"id":device.key(),"name":device.name})).collect::<Vec<_>>()}),
        CallUpdate::Selected { input, output } => json!({"type":"selectedDevices","input":device_choice_id(input),"output":device_choice_id(output)}),
        CallUpdate::Camera(enabled) => json!({"type":"camera","enabled":enabled}),
        CallUpdate::Cameras(cameras) => json!({"type":"cameras","items":cameras.iter().map(|camera| json!({"id":camera.key,"name":camera.name})).collect::<Vec<_>>()}),
        CallUpdate::Roster(roster) => {
            json!({"type":"roster","count":roster.len(),"isOrganizer":roster.iter().any(|person| own_mri == Some(person.mri.as_str()) && person.organizer),"participants":roster.iter().filter(|person| own_mri != Some(person.mri.as_str())).map(|person| json!({"id":person.mri,"name":person.display_name,"hasVideo":person.has_video,"sharing":person.sharing,"muted":person.muted,"inLobby":person.in_lobby,"organizer":person.organizer,"handRaised":person.hand.is_some()})).collect::<Vec<_>>()})
        }
        CallUpdate::ScreenShare(source) => json!({"type":"screenShare","active":source.is_some()}),
        CallUpdate::LocalShare(source) => {
            json!({"type":"localScreenShare","active":source.is_some()})
        }
        CallUpdate::ShareSources(sources) => {
            json!({"type":"shareSources","sources":sources.iter().map(|source| json!({"id":source.id,"kind":match source.kind { ShareKind::Screen => "screen", ShareKind::Window => "window" },"title":source.title})).collect::<Vec<_>>()})
        }
        CallUpdate::Reaction { mri, reaction } => {
            json!({"type":"reaction","participant":mri,"value":format!("{reaction:?}")})
        }
        CallUpdate::OwnHand(hand) => json!({"type":"ownHand","raised":hand.is_some()}),
        CallUpdate::Captions(state) => json!({"type":"captions","state":match state { calling::CaptionState::Off => "off", calling::CaptionState::Starting => "starting", calling::CaptionState::On => "on", calling::CaptionState::Failed(_) => "failed" }}),
        CallUpdate::Caption(entry) => json!({"type":"caption","id":entry.id,"name":entry.display_name,"text":entry.text,"final":entry.is_final}),
        CallUpdate::Recording(active) => json!({"type":"recording","active":active}),
        CallUpdate::RecordingPending(active) => json!({"type":"recordingPending","active":active}),
        CallUpdate::Transcribing(active) => json!({"type":"transcribing","active":active}),
        CallUpdate::ConsentRequired(required) => json!({"type":"recordingConsent","required":required}),
        CallUpdate::Capability(capability) => json!({"type":"capability","locked":capability.locked,"recordingAllowed":capability.allow_cloud_recording,"transcriptionAllowed":capability.allow_transcription}),
        CallUpdate::MeetingChat(message) => json!({"type":"meetingChat","message":message}),
        CallUpdate::VideoStopped(key) => json!({"type":"videoStopped","key":video_key_name(key)}),
        CallUpdate::Organizer { action, outcome } if action == "invite" => {
            json!({"type":"organizer","action":action,"success":outcome.is_ok()})
        }
        CallUpdate::Organizer { .. } => {
            json!({"type":"activity","detail":format!("{update:?}")})
        }
        CallUpdate::Notice(message) => json!({"type":"notice","message":message}),
        _ => json!({"type":"activity","detail":format!("{update:?}")}),
    }
}

fn device_choice_id(choice: &calling::DeviceChoice) -> &str {
    match choice {
        calling::DeviceChoice::SystemDefault => "system-default",
        calling::DeviceChoice::Device(id) => id,
    }
}

fn share_kind(value: &str) -> Result<ShareKind, AppError> {
    match value {
        "screen" => Ok(ShareKind::Screen),
        "window" => Ok(ShareKind::Window),
        _ => Err(AppError::new(
            "meeting_share_kind",
            "Tipo de compartilhamento inválido.",
        )),
    }
}

fn same_device_name(native_name: &str, requested_name: &str) -> bool {
    native_name
        .trim()
        .eq_ignore_ascii_case(requested_name.trim())
}

fn resolve_audio_choice(
    devices: &[calling::devices::AudioDevice],
    device_id: Option<&str>,
    device_label: Option<&str>,
) -> Option<calling::devices::DeviceChoice> {
    let selected = device_id
        .filter(|id| !id.trim().is_empty())
        .and_then(|id| devices.iter().find(|device| device.key() == id))
        .or_else(|| {
            device_label
                .filter(|label| !label.trim().is_empty())
                .and_then(|label| {
                    devices
                        .iter()
                        .find(|device| same_device_name(&device.name, label))
                })
        });
    selected.map(|device| calling::devices::DeviceChoice::Device(device.key()))
}

fn video_key_name(key: &VideoKey) -> String {
    match key {
        VideoKey::Person(mri) => format!("person:{mri}"),
        VideoKey::Screen => "screen".into(),
        VideoKey::LocalCamera => "local-camera".into(),
        VideoKey::LocalScreen => "local-screen".into(),
    }
}
