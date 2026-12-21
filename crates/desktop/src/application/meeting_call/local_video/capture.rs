//! Capture for local video.
use super::*;

#[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
pub(in crate::application::meeting_call) async fn start_local_video_worker(
    kind: LocalVideoKind,
    generation: u64,
    current_camera_generation: Option<Arc<AtomicU64>>,
    source: VideoSourceId,
    events: mpsc::Sender<LocalVideoEvent>,
    failures: mpsc::UnboundedSender<LocalVideoFailure>,
    media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
) -> Result<LocalVideoWorker, String> {
    tokio::task::spawn_blocking(move || {
        LocalVideoWorker::start(
            kind,
            generation,
            current_camera_generation,
            source,
            events,
            failures,
            media_effects,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(in crate::application::meeting_call) async fn start_local_camera_worker(
    generation: u64,
    current_camera_generation: Arc<AtomicU64>,
    camera_device_id: Option<&str>,
    events: mpsc::Sender<LocalVideoEvent>,
    failures: mpsc::UnboundedSender<LocalVideoFailure>,
    media_effects: Option<Arc<native_media_effects::NativeMediaEffects>>,
) -> Result<LocalVideoWorker, String> {
    let source = camera_device_id
        .filter(|id| !id.is_empty())
        .map(|id| VideoSourceId::Camera(id.to_owned()))
        .unwrap_or(VideoSourceId::DefaultCamera);
    start_local_video_worker(
        LocalVideoKind::Camera,
        generation,
        Some(current_camera_generation),
        source,
        events,
        failures,
        media_effects,
    )
    .await
}

pub fn discover_screen_share_sources() -> Result<Vec<ScreenShareSourceInfo>, String> {
    let sources = NativeMediaEngine::for_host()
        .realtime_video_io()
        .discover_screen_sources()
        .map_err(|error| error.to_string())?;
    Ok(sources
        .into_iter()
        .filter_map(|source| {
            let kind = match source.kind {
                superiorteams_media_engine::VideoSourceKind::Display => {
                    ScreenShareSourceKind::Display
                }
                superiorteams_media_engine::VideoSourceKind::Window => {
                    ScreenShareSourceKind::Window
                }
                superiorteams_media_engine::VideoSourceKind::Camera => return None,
            };
            source.available.then_some(ScreenShareSourceInfo {
                id: source.id,
                name: source.name,
                kind,
                width: source.width,
                height: source.height,
                available: source.available,
            })
        })
        .collect())
}

pub(crate) fn resolve_screen_share_source(
    selection: ScreenShareSelection,
) -> Option<VideoSourceId> {
    let source_id = selection.id.parse::<u32>().ok()?;
    Some(match selection.kind {
        ScreenShareSourceKind::Display => VideoSourceId::Display(source_id),
        ScreenShareSourceKind::Window => VideoSourceId::Window(source_id),
    })
}
