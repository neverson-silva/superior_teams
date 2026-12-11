use superiorteams_media_engine::{
    AudioDirection, AudioEndpoints, NativeMediaEngine, VideoCaptureRequest, VideoCaptureSession,
    VideoIoError, VideoPreviewFrame, VideoSourceId,
};

#[derive(Clone, Debug)]
pub(crate) struct MediaDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

pub(crate) fn discover_cameras() -> Result<Vec<MediaDeviceInfo>, String> {
    NativeMediaEngine::for_host()
        .realtime_video_io()
        .discover_cameras()
        .map(|cameras| {
            cameras
                .into_iter()
                .enumerate()
                .map(|(index, camera)| MediaDeviceInfo {
                    id: camera.id,
                    name: camera.name,
                    is_default: index == 0,
                })
                .collect()
        })
        .map_err(|error| error.to_string())
}

pub(crate) fn discover_audio_devices()
-> Result<(Vec<MediaDeviceInfo>, Vec<MediaDeviceInfo>), String> {
    let endpoints = NativeMediaEngine::for_host()
        .devices()
        .discover_devices(AudioEndpoints)
        .map_err(|error| error.to_string())?;
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for endpoint in endpoints {
        let device = MediaDeviceInfo {
            id: endpoint.id,
            name: endpoint.name,
            is_default: endpoint.is_default,
        };
        match endpoint.direction {
            AudioDirection::Input => inputs.push(device),
            AudioDirection::Output => outputs.push(device),
        }
    }
    Ok((inputs, outputs))
}

pub(crate) struct CameraPreviewCapture {
    engine: NativeMediaEngine,
    session: Box<dyn VideoCaptureSession>,
}

impl CameraPreviewCapture {
    pub(crate) fn open(camera_id: Option<&str>) -> Result<Self, String> {
        let engine = NativeMediaEngine::for_host();
        let source = camera_id
            .filter(|id| !id.is_empty())
            .map(|id| VideoSourceId::Camera(id.to_owned()))
            .unwrap_or(VideoSourceId::DefaultCamera);
        let session = engine
            .realtime_video_io()
            .start_capture(VideoCaptureRequest {
                source,
                frames_per_second: 30,
                queue_capacity: 2,
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { engine, session })
    }

    pub(crate) fn next_preview_frame(&mut self) -> Result<Option<VideoPreviewFrame>, String> {
        let Some(frame) = self
            .session
            .try_next_frame()
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        self.engine
            .realtime_video_io()
            .copy_for_preview(&frame)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn stop(&mut self) -> Result<(), String> {
        self.session
            .stop()
            .map_err(|error: VideoIoError| error.to_string())
    }
}

pub(crate) fn check_audio_devices(
    input_id: Option<&str>,
    output_id: Option<&str>,
    cancelled: impl Fn() -> bool,
) -> Result<(), String> {
    NativeMediaEngine::for_host()
        .audio()
        .check_devices(input_id, output_id, cancelled, |_level| true)
        .map_err(|error| error.to_string())
}
