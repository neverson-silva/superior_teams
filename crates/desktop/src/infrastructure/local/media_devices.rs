use std::sync::{Arc, mpsc};

use crate::domain::media::{VideoPreviewFormat, VideoPreviewFrameData};
use native_media_effects::{NativeMediaEffects, VideoControlPort, VideoEffectsProcessor};
use superiorteams_media_engine::{
    AudioDirection, AudioEndpoints, NativeMediaEngine, VideoCaptureSession, VideoIoError,
    VideoPreviewFrame, VideoPreviewPixelFormat, VideoProcessor,
    core::{
        clock::TimestampClockDomain,
        frame::{
            Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
        },
    },
};

#[cfg(target_os = "macos")]
use superiorteams_media_engine::{CameraAccess, MicrophoneAccess};

#[cfg(target_os = "linux")]
pub(crate) fn check_pipewire_audio_backend() -> Result<(), String> {
    superiorteams_media_engine::discover_linux_pipewire_audio_sources()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn spawn_video_processor_init(
    fx: &Arc<NativeMediaEffects>,
) -> mpsc::Receiver<VideoEffectsProcessor> {
    let (tx, rx) = mpsc::sync_channel(1);
    let fx_bg = Arc::clone(fx);
    let _ = std::thread::Builder::new()
        .name("superior-effects-init".into())
        .spawn(move || {
            if let Ok(proc) = fx_bg.create_video_pipeline() {
                let _ = tx.send(proc);
            }
        });
    rx
}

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
    inputs.sort_by_key(|device| !device.is_default);
    outputs.sort_by_key(|device| !device.is_default);
    Ok((inputs, outputs))
}

#[cfg(target_os = "macos")]
pub(crate) fn request_meeting_camera_access(
    still_current: impl Fn() -> bool,
) -> Result<bool, String> {
    use std::sync::mpsc::RecvTimeoutError;

    // AVFoundation's capture adapter does not prompt while opening a stream.
    // Recheck consent when the camera is enabled and wait on the blocking
    // capture worker, while remaining cancellable if the user turns it off.
    let engine = NativeMediaEngine::for_host();
    let decision = engine
        .permissions()
        .request_permission(CameraAccess)
        .map_err(|_| String::from("camera_permission_request_failed"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);

    loop {
        if !still_current() {
            return Ok(false);
        }
        match decision.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(true) => return Ok(true),
            Ok(false) => return Err(String::from("camera_permission_denied")),
            Err(RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {}
            Err(RecvTimeoutError::Timeout) => {
                return Err(String::from("camera_permission_request_timeout"));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(String::from("camera_permission_request_failed"));
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn request_meeting_microphone_access(
    still_current: impl Fn() -> bool,
) -> Result<bool, String> {
    use std::sync::mpsc::RecvTimeoutError;

    let engine = NativeMediaEngine::for_host();
    let decision = engine
        .permissions()
        .request_permission(MicrophoneAccess)
        .map_err(|_| String::from("microphone_permission_request_failed"))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);

    loop {
        if !still_current() {
            return Ok(false);
        }
        match decision.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(true) => return Ok(true),
            Ok(false) => return Err(String::from("microphone_permission_denied")),
            Err(RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {}
            Err(RecvTimeoutError::Timeout) => {
                return Err(String::from("microphone_permission_request_timeout"));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(String::from("microphone_permission_request_failed"));
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn request_startup_media_access(
    request_screen: bool,
) -> tokio::sync::oneshot::Receiver<()> {
    let (complete, decision) = tokio::sync::oneshot::channel();
    // The permission port publishes an OS decision through a blocking receiver.
    // A dedicated thread keeps that wait off both GPUI and the async runtime.
    let worker = std::thread::Builder::new()
        .name("superior-startup-permissions".into())
        .spawn(move || {
            let engine = NativeMediaEngine::for_host();
            if let Ok(camera) = engine.permissions().request_permission(CameraAccess) {
                let _ = camera.recv();
            }
            if let Ok(microphone) = engine.permissions().request_permission(MicrophoneAccess) {
                let _ = microphone.recv();
            }
            if request_screen && !superiorteams_media_engine::screen_capture_access_granted() {
                superiorteams_media_engine::request_screen_capture_access();
            }
            let _ = complete.send(());
        });
    if let Err(error) = worker {
        eprintln!("[permissions] startup requests could not start: {error}");
    }
    decision
}

pub(crate) struct CameraPreviewCapture {
    engine: NativeMediaEngine,
    session: Box<dyn VideoCaptureSession>,
    effects: Option<Arc<NativeMediaEffects>>,
    video_processor: Option<VideoEffectsProcessor>,
    pending_processor: Option<mpsc::Receiver<VideoEffectsProcessor>>,
    processor_init_failed: bool,
}

impl CameraPreviewCapture {
    pub(crate) fn open(
        camera_id: Option<&str>,
        effects: Option<Arc<NativeMediaEffects>>,
    ) -> Result<Self, String> {
        // Initialize the effects GPU/segmentation pipeline only when an effect is
        // actually active so opening a plain camera preview allocates zero extra
        // wgpu devices, GPU buffers, or ONNX sessions.
        let pending_processor = effects
            .as_ref()
            .filter(|fx| !fx.video().config().is_bypass())
            .map(spawn_video_processor_init);

        let engine = NativeMediaEngine::for_host();
        // Attach to the shared capture host: the camera is opened only if no
        // session for it is running (for example while a join keeps it warm).
        let session: Box<dyn VideoCaptureSession> = Box::new(super::camera_capture_hub::acquire(
            camera_id.filter(|id| !id.is_empty()),
        )?);
        Ok(Self {
            engine,
            session,
            effects,
            video_processor: None,
            pending_processor,
            processor_init_failed: false,
        })
    }

    fn poll_pending_processor(&mut self) {
        if self.video_processor.is_some() {
            return;
        }
        let Some(rx) = self.pending_processor.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(proc) => {
                self.video_processor = Some(proc);
                self.pending_processor = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_processor = None;
                self.processor_init_failed = true;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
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

        self.poll_pending_processor();

        let should_process = self
            .effects
            .as_ref()
            .is_some_and(|fx| !fx.video().config().is_bypass());

        if !should_process {
            // Release GPU/segmentation state when effects are turned off so idle
            // calls/prejoin do not retain wgpu buffers or ONNX workspaces.
            self.video_processor = None;
            self.pending_processor = None;
            self.processor_init_failed = false;
            return Ok(Some(preview));
        }

        if self.video_processor.is_none()
            && self.pending_processor.is_none()
            && !self.processor_init_failed
            && let Some(fx) = &self.effects
        {
            self.pending_processor = Some(spawn_video_processor_init(fx));
        }
        let Some(processor) = self.video_processor.as_mut() else {
            return Ok(Some(preview));
        };

        let w = preview.width;
        let h = preview.height;
        let cpu_frame = build_bgra_video_frame(
            &preview,
            frame.metadata().sequence,
            frame.metadata().timestamp_ns,
        )?;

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

impl Drop for CameraPreviewCapture {
    fn drop(&mut self) {
        self.video_processor = None;
        self.pending_processor = None;
    }
}

fn build_bgra_video_frame(
    preview: &VideoPreviewFrame,
    sequence: u64,
    timestamp_ns: u64,
) -> Result<VideoFrame, String> {
    let bgra_bytes = preview_frame_to_bgra(preview)?;
    let w = preview.width;
    let h = preview.height;
    let meta = VideoFrameMetadata {
        sequence,
        timestamp_ns,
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
    VideoFrame::from_cpu(meta, Arc::<[u8]>::from(bgra_bytes)).map_err(|e| e.to_string())
}

fn preview_frame_to_bgra(preview: &VideoPreviewFrame) -> Result<Vec<u8>, String> {
    match preview.format {
        VideoPreviewPixelFormat::Bgra8 => Ok(preview.pixels.clone()),
        VideoPreviewPixelFormat::I420 => {
            i420_to_bgra_fast(preview).ok_or_else(|| "quadro de preview I420 truncado".to_owned())
        }
    }
}

/// Fast integer 2x2-block I420 -> BGRA converter (computes chroma UV once per
/// 4 pixels instead of once per pixel, dramatically faster in both dev and release).
pub(crate) fn i420_to_bgra_fast(preview: &VideoPreviewFrame) -> Option<Vec<u8>> {
    i420_to_bgra_fast_bytes(
        preview.width,
        preview.height,
        preview.chroma_width,
        preview.chroma_height,
        &preview.pixels,
    )
}

pub(crate) fn video_preview_frame_data_to_bgra(preview: &VideoPreviewFrameData) -> Option<Vec<u8>> {
    let width = usize::try_from(preview.width).ok()?;
    let height = usize::try_from(preview.height).ok()?;
    let expected_len = width.checked_mul(height)?.checked_mul(4)?;
    match preview.format {
        VideoPreviewFormat::Bgra8 => {
            (preview.pixels.len() == expected_len).then(|| preview.pixels.clone())
        }
        VideoPreviewFormat::I420 => {
            (usize::try_from(preview.chroma_width).ok()? == width.div_ceil(2)
                && usize::try_from(preview.chroma_height).ok()? == height.div_ceil(2))
            .then_some(())?;
            let bgra = i420_to_bgra_fast_bytes(
                preview.width,
                preview.height,
                preview.chroma_width,
                preview.chroma_height,
                &preview.pixels,
            )?;
            (bgra.len() == expected_len).then_some(bgra)
        }
    }
}

fn i420_to_bgra_fast_bytes(
    width: u32,
    height: u32,
    chroma_width: u32,
    chroma_height: u32,
    pixels: &[u8],
) -> Option<Vec<u8>> {
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    let y_len = w.checked_mul(h)?;
    let uv_w = usize::try_from(chroma_width).ok()?;
    let uv_h = usize::try_from(chroma_height).ok()?;
    if uv_w != w.div_ceil(2) || uv_h != h.div_ceil(2) {
        return None;
    }
    let u_len = uv_w.checked_mul(uv_h)?;
    if pixels.len() < y_len.checked_add(u_len.checked_mul(2)?)? {
        return None;
    }
    let y_plane = &pixels[..y_len];
    let u_plane = &pixels[y_len..y_len + u_len];
    let v_plane = &pixels[y_len + u_len..y_len + u_len * 2];
    let mut bgra = vec![0u8; y_len.checked_mul(4)?];

    #[inline(always)]
    fn write_px(dst: &mut [u8], y_byte: u8, r_uv: i32, g_uv: i32, b_uv: i32) {
        let c = 298 * (i32::from(y_byte) - 16).max(0) + 128;
        dst[0] = ((c + b_uv) >> 8).clamp(0, 255) as u8;
        dst[1] = ((c + g_uv) >> 8).clamp(0, 255) as u8;
        dst[2] = ((c + r_uv) >> 8).clamp(0, 255) as u8;
        dst[3] = 255;
    }

    let row_bytes = w * 4;
    let even_h = h & !1;
    let even_w = w & !1;
    for row_pair in 0..(even_h / 2) {
        let y0 = row_pair * 2;
        let y_row0 = &y_plane[y0 * w..(y0 + 1) * w];
        let y_row1 = &y_plane[(y0 + 1) * w..(y0 + 2) * w];
        let u_row = &u_plane[row_pair * uv_w..(row_pair + 1) * uv_w];
        let v_row = &v_plane[row_pair * uv_w..(row_pair + 1) * uv_w];
        let (dst0, dst1) = bgra[y0 * row_bytes..(y0 + 2) * row_bytes].split_at_mut(row_bytes);

        for col_pair in 0..(even_w / 2) {
            let u = i32::from(u_row[col_pair]) - 128;
            let v = i32::from(v_row[col_pair]) - 128;
            let r_uv = 409 * v;
            let g_uv = -100 * u - 208 * v;
            let b_uv = 516 * u;
            let x = col_pair * 2;
            let px = x * 4;
            write_px(&mut dst0[px..px + 4], y_row0[x], r_uv, g_uv, b_uv);
            write_px(&mut dst0[px + 4..px + 8], y_row0[x + 1], r_uv, g_uv, b_uv);
            write_px(&mut dst1[px..px + 4], y_row1[x], r_uv, g_uv, b_uv);
            write_px(&mut dst1[px + 4..px + 8], y_row1[x + 1], r_uv, g_uv, b_uv);
        }
        if even_w < w {
            let col_pair = even_w / 2;
            let u = i32::from(u_row[col_pair]) - 128;
            let v = i32::from(v_row[col_pair]) - 128;
            let r_uv = 409 * v;
            let g_uv = -100 * u - 208 * v;
            let b_uv = 516 * u;
            let px = even_w * 4;
            write_px(&mut dst0[px..px + 4], y_row0[even_w], r_uv, g_uv, b_uv);
            write_px(&mut dst1[px..px + 4], y_row1[even_w], r_uv, g_uv, b_uv);
        }
    }
    if even_h < h {
        let y_row = &y_plane[even_h * w..(even_h + 1) * w];
        let u_row = &u_plane[(even_h / 2) * uv_w..((even_h / 2) + 1) * uv_w];
        let v_row = &v_plane[(even_h / 2) * uv_w..((even_h / 2) + 1) * uv_w];
        let dst = &mut bgra[even_h * row_bytes..(even_h + 1) * row_bytes];
        for col in 0..w {
            let u = i32::from(u_row[col / 2]) - 128;
            let v = i32::from(v_row[col / 2]) - 128;
            write_px(
                &mut dst[col * 4..col * 4 + 4],
                y_row[col],
                409 * v,
                -100 * u - 208 * v,
                516 * u,
            );
        }
    }
    Some(bgra)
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
