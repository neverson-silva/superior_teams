use std::sync::Arc;

use native_media_effects::{NativeMediaEffects, VideoControlPort, VideoEffectsProcessor};
use superiorteams_media_engine::{
    AudioDirection, AudioEndpoints, NativeMediaEngine, VideoCaptureRequest, VideoCaptureSession,
    VideoIoError, VideoPreviewFrame, VideoPreviewPixelFormat, VideoProcessor, VideoSourceId,
    core::{
        clock::TimestampClockDomain,
        frame::{
            Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata,
            VideoPlaneLayout,
        },
    },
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
    effects: Option<Arc<NativeMediaEffects>>,
    video_processor: Option<VideoEffectsProcessor>,
    frame_sequence: u64,
}

impl CameraPreviewCapture {
    pub(crate) fn open(
        camera_id: Option<&str>,
        effects: Option<Arc<NativeMediaEffects>>,
    ) -> Result<Self, String> {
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
        let video_processor = effects
            .as_ref()
            .and_then(|fx| fx.create_video_pipeline().ok());
        Ok(Self {
            engine,
            session,
            effects,
            video_processor,
            frame_sequence: 0,
        })
    }

    pub(crate) fn next_preview_frame(&mut self) -> Result<Option<VideoPreviewFrame>, String> {
        let Some(frame) = self
            .session
            .try_next_frame()
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        let preview = self
            .engine
            .realtime_video_io()
            .copy_for_preview(&frame)
            .map_err(|error| error.to_string())?;

        let should_process = self
            .effects
            .as_ref()
            .is_some_and(|fx| !fx.video().config().is_bypass());
        if !should_process {
            return Ok(Some(preview));
        }

        let Some(processor) = self.video_processor.as_mut() else {
            return Ok(Some(preview));
        };

        let bgra_bytes = preview_frame_to_bgra(&preview)?;
        let w = preview.width;
        let h = preview.height;
        self.frame_sequence = self.frame_sequence.wrapping_add(1);
        let meta = VideoFrameMetadata {
            sequence: self.frame_sequence,
            timestamp_ns: frame.metadata().timestamp_ns,
            clock_domain: TimestampClockDomain::SystemMonotonic,
            format: VideoFormat {
                pixel_format: PixelFormat::Bgra8,
                width: w,
                height: h,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: (w as usize) * 4,
                    rows: h as usize,
                }],
                colorimetry: Colorimetry::default(),
                bit_depth: 8,
            },
        };
        let cpu_frame =
            VideoFrame::from_cpu(meta, Arc::<[u8]>::from(bgra_bytes)).map_err(|e| e.to_string())?;

        match processor.process(cpu_frame) {
            Ok(processed) => {
                if let Some(bytes) = processed.cpu_bytes() {
                    Ok(Some(VideoPreviewFrame {
                        format: VideoPreviewPixelFormat::Bgra8,
                        width: w,
                        height: h,
                        chroma_width: 0,
                        chroma_height: 0,
                        pixels: bytes.to_vec(),
                    }))
                } else {
                    Ok(Some(preview))
                }
            }
            Err(_) => Ok(Some(preview)),
        }
    }

    pub(crate) fn stop(&mut self) -> Result<(), String> {
        self.session
            .stop()
            .map_err(|error: VideoIoError| error.to_string())
    }
}

fn preview_frame_to_bgra(preview: &VideoPreviewFrame) -> Result<Vec<u8>, String> {
    match preview.format {
        VideoPreviewPixelFormat::Bgra8 => Ok(preview.pixels.clone()),
        VideoPreviewPixelFormat::I420 => {
            let w = preview.width as usize;
            let h = preview.height as usize;
            let y_len = w * h;
            let uv_w = preview.chroma_width as usize;
            let uv_h = preview.chroma_height as usize;
            let u_len = uv_w * uv_h;
            if preview.pixels.len() < y_len + u_len * 2 {
                return Err("quadro de preview I420 truncado".to_owned());
            }
            let y_plane = &preview.pixels[..y_len];
            let u_plane = &preview.pixels[y_len..y_len + u_len];
            let v_plane = &preview.pixels[y_len + u_len..y_len + u_len * 2];
            let mut bgra = vec![0u8; y_len * 4];
            for row in 0..h {
                for col in 0..w {
                    let y = y_plane[row * w + col] as f32 - 16.0;
                    let u = u_plane[(row / 2) * uv_w + (col / 2)] as f32 - 128.0;
                    let v = v_plane[(row / 2) * uv_w + (col / 2)] as f32 - 128.0;
                    let r = (1.164_f32 * y + 1.596_f32 * v).round().clamp(0.0, 255.0) as u8;
                    let g = (1.164_f32 * y - 0.392_f32 * u - 0.813_f32 * v)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    let b = (1.164_f32 * y + 2.017_f32 * u).round().clamp(0.0, 255.0) as u8;
                    let off = (row * w + col) * 4;
                    bgra[off] = b;
                    bgra[off + 1] = g;
                    bgra[off + 2] = r;
                    bgra[off + 3] = 255;
                }
            }
            Ok(bgra)
        }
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
