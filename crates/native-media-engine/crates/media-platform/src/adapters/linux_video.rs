//! Linux realtime camera, screen and codec bridge for the platform-neutral
//! `VideoIoPort` contract.
//!
//! Camera capture prefers a supported MJPEG mode when FFmpeg is available,
//! then decodes it to an owned BGRA frame. V4L2 raw capture remains the native
//! fallback, normalizing common camera packings at the capture boundary. Other
//! camera formats can use the installed FFmpeg V4L2 decoder after a first-frame
//! probe. Screen capture always goes through the XDG ScreenCast portal so
//! the desktop owns source selection and consent on both X11 and Wayland.

use std::{
    io::{self, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(debug_assertions)]
use std::io::Write as _;
#[cfg(debug_assertions)]
use std::sync::atomic::AtomicU64;

use crossbeam_queue::ArrayQueue;
use superiorteams_media_application::ports::{
    video_codec::{
        VideoDecoderPort, VideoDecoderSessionPort, VideoEncoderPort, VideoEncoderSessionPort,
    },
    video_io::{
        MAX_VIDEO_PREVIEW_PIXELS, RealtimeVideoDecoder, RealtimeVideoEncoder, VideoCaptureRequest,
        VideoCaptureSession, VideoIoError, VideoIoPort, VideoPreviewFrame, VideoPreviewPixelFormat,
        VideoPreviewProcessor, VideoProcessingSettings, VideoSourceId, VideoSourceInfo,
        VideoSourceKind, video_preview_pixels,
    },
};
use superiorteams_media_core::{
    codec::{EncodedVideoStreamConfig, HardwareAccelerationPolicy, VideoEncoderConfig},
    frame::{
        ColorRange, MatrixCoefficients, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata,
        VideoPlaneLayout,
    },
    processing::VideoProcessor,
};
use v4l::{
    Device,
    video::{Capture as _, capture::Parameters as CaptureParameters},
};

use super::NativePlatformAdapters;
use crate::{
    LinuxCameraDeviceAccess, LinuxCameraDeviceInfo, LinuxPipeWireNativeVideoFrame,
    LinuxPortalNativeVideoFrame, LinuxPortalScreenCaptureRequest, LinuxPortalScreenCaptureSession,
    LinuxPortalSourceSelection, LinuxV4l2Capture, LinuxV4l2CaptureModeRequest,
    LinuxV4l2NativeVideoFrame, LinuxVideoDecoder, LinuxVideoDecoderRequest, LinuxVideoEncoder,
    LinuxVideoEncoderRequest, discover_v4l2_cameras, linux::LinuxVulkanDmaBufVideoFrame,
    preferred_linux_v4l2_fourcc, start_portal_screen_capture,
};

const PORTAL_PICKER_DISPLAY_SOURCE_ID: u32 = 0;
const PORTAL_PICKER_WINDOW_SOURCE_ID: u32 = 1;
const CAMERA_DECODE_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const CAMERA_DECODE_STARTUP_POLL: Duration = Duration::from_millis(4);

enum LinuxRealtimeCapture {
    V4l2(LinuxV4l2Capture),
    Ffmpeg(LinuxFfmpegCameraCapture),
    Portal(LinuxPortalScreenCaptureSession),
}

struct LinuxRealtimeCaptureSession {
    capture: LinuxRealtimeCapture,
    frame_interval_ns: Option<u64>,
    last_delivered_timestamp_ns: Option<u64>,
}

impl VideoCaptureSession for LinuxRealtimeCaptureSession {
    fn try_next_frame(&mut self) -> Result<Option<VideoFrame>, VideoIoError> {
        let mut attempts = 0;
        loop {
            let next = match &mut self.capture {
                LinuxRealtimeCapture::V4l2(capture) => capture.try_next_frame(),
                LinuxRealtimeCapture::Ffmpeg(capture) => capture.try_next_frame()?,
                LinuxRealtimeCapture::Portal(capture) => capture
                    .try_next_screen_frame()
                    .map_err(|error| VideoIoError::Adapter(error.to_string()))?,
            };
            let Some(frame) = next else {
                return Ok(None);
            };
            let timestamp_ns = frame.metadata().timestamp_ns;
            let too_early = self
                .last_delivered_timestamp_ns
                .zip(self.frame_interval_ns)
                .is_some_and(|(last, interval)| timestamp_ns.saturating_sub(last) < interval);
            if too_early {
                attempts += 1;
                // Keep each poll bounded if the source queue is continuously
                // full of frames above the requested output rate.
                if attempts < 16 {
                    continue;
                }
                return Ok(None);
            }
            self.last_delivered_timestamp_ns = Some(timestamp_ns);
            return Ok(Some(frame));
        }
    }

    fn stop(&mut self) -> Result<(), VideoIoError> {
        match &mut self.capture {
            LinuxRealtimeCapture::V4l2(capture) => capture
                .stop()
                .map_err(|error| VideoIoError::Adapter(error.to_string())),
            LinuxRealtimeCapture::Ffmpeg(capture) => capture.stop().map_err(VideoIoError::Adapter),
            LinuxRealtimeCapture::Portal(capture) => capture
                .stop()
                .map_err(|error| VideoIoError::Adapter(error.to_string())),
        }
    }
}

impl VideoIoPort for NativePlatformAdapters {
    fn discover_cameras(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError> {
        discover_v4l2_cameras()
            .map(|cameras| cameras.into_iter().map(camera_source_info).collect())
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn discover_screen_sources(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError> {
        // XDG ScreenCast intentionally owns the monitor/window inventory. The
        // portal does not provide a non-interactive list that we can expose to
        // the app without opening a picker and collecting consent. These two
        // entries identify the consented desktop-picker routes; the selected
        // source itself is returned by the active Portal session.
        if !has_graphical_session() {
            return Ok(Vec::new());
        }
        Ok(vec![
            VideoSourceInfo {
                id: PORTAL_PICKER_DISPLAY_SOURCE_ID.to_string(),
                name: "Tela (seletor seguro do desktop)".into(),
                kind: VideoSourceKind::Display,
                width: None,
                height: None,
                available: true,
            },
            VideoSourceInfo {
                id: PORTAL_PICKER_WINDOW_SOURCE_ID.to_string(),
                name: "Janela (seletor seguro do desktop)".into(),
                kind: VideoSourceKind::Window,
                width: None,
                height: None,
                available: true,
            },
        ])
    }

    fn start_capture(
        &self,
        request: VideoCaptureRequest,
    ) -> Result<Box<dyn VideoCaptureSession>, VideoIoError> {
        if request.queue_capacity == 0 || request.frames_per_second == 0 {
            return Err(VideoIoError::InvalidRequest(
                "queue capacity and frame rate must be positive".into(),
            ));
        }

        let capture = match request.source {
            VideoSourceId::DefaultCamera | VideoSourceId::Camera(_) => {
                let camera = resolve_camera(&request.source)?;
                start_camera_capture(&camera, request.frames_per_second, request.queue_capacity)?
            }
            VideoSourceId::Display(display_id) => {
                if display_id != PORTAL_PICKER_DISPLAY_SOURCE_ID {
                    return Err(VideoIoError::InvalidRequest(
                        "Linux screen sources are selected in the desktop portal picker; refresh the source list".into(),
                    ));
                }
                LinuxRealtimeCapture::Portal(
                    start_portal_screen_capture(LinuxPortalScreenCaptureRequest {
                        selection: LinuxPortalSourceSelection::Monitor,
                    })
                    .map_err(VideoIoError::Adapter)?,
                )
            }
            VideoSourceId::Window(window_id) => {
                if window_id != PORTAL_PICKER_WINDOW_SOURCE_ID {
                    return Err(VideoIoError::InvalidRequest(
                        "Linux window sources are selected in the desktop portal picker; refresh the source list".into(),
                    ));
                }
                LinuxRealtimeCapture::Portal(
                    start_portal_screen_capture(LinuxPortalScreenCaptureRequest {
                        selection: LinuxPortalSourceSelection::Window,
                    })
                    .map_err(VideoIoError::Adapter)?,
                )
            }
        };
        let capture_fps = match &capture {
            LinuxRealtimeCapture::V4l2(capture) => negotiated_fps(capture.mode())
                .map(|fps| request.frames_per_second.min(fps))
                .unwrap_or(request.frames_per_second),
            LinuxRealtimeCapture::Ffmpeg(capture) => {
                request.frames_per_second.min(capture.output_fps)
            }
            LinuxRealtimeCapture::Portal(_) => request.frames_per_second,
        };

        Ok(Box::new(LinuxRealtimeCaptureSession {
            capture,
            frame_interval_ns: Some(1_000_000_000_u64 / u64::from(capture_fps.max(1))),
            last_delivered_timestamp_ns: None,
        }))
    }

    fn copy_for_preview(&self, frame: &VideoFrame) -> Result<VideoPreviewFrame, VideoIoError> {
        copy_linux_frame_for_preview(frame)
    }

    fn open_preview_processor(&self) -> Result<Box<dyn VideoPreviewProcessor>, VideoIoError> {
        Ok(Box::new(LinuxPreviewProcessor))
    }

    fn open_encoder(
        &self,
        config: VideoEncoderConfig,
        _first_frame: &VideoFrame,
        packet_queue_capacity: usize,
        max_packet_bytes: usize,
    ) -> Result<Box<dyn RealtimeVideoEncoder>, VideoIoError> {
        let target_width = config.width;
        let target_height = config.height;
        let encoder = self
            .open_video_encoder(LinuxVideoEncoderRequest {
                config,
                packet_queue_capacity,
                max_packet_bytes,
            })
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        Ok(Box::new(LinuxRealtimeEncoder {
            encoder,
            target_width,
            target_height,
            video_processor: None,
            processing_notice: None,
            latest_processed_frame: None,
        }))
    }

    fn open_decoder(
        &self,
        stream_config: Arc<EncodedVideoStreamConfig>,
        acceleration: HardwareAccelerationPolicy,
        frame_queue_capacity: usize,
    ) -> Result<Box<dyn RealtimeVideoDecoder>, VideoIoError> {
        let decoder = self
            .open_video_decoder(LinuxVideoDecoderRequest {
                stream_config,
                acceleration,
                frame_queue_capacity,
            })
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        Ok(Box::new(LinuxRealtimeDecoder(decoder)))
    }
}

fn has_graphical_session() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some())
}

fn camera_source_info(camera: LinuxCameraDeviceInfo) -> VideoSourceInfo {
    let id = camera
        .stable_id
        .clone()
        .unwrap_or_else(|| camera.path.to_string_lossy().into_owned());
    let first_size = camera
        .supported_modes
        .iter()
        .filter_map(|mode| parse_mode_description(mode))
        .find(|mode| mode.width > 0 && mode.height > 0);
    VideoSourceInfo {
        id,
        name: camera
            .label
            .unwrap_or_else(|| camera.path.to_string_lossy().into_owned()),
        kind: VideoSourceKind::Camera,
        width: first_size.as_ref().map(|mode| mode.width),
        height: first_size.as_ref().map(|mode| mode.height),
        available: matches!(camera.access, LinuxCameraDeviceAccess::Available)
            && camera.streaming_io
            && (camera.single_planar_capture || camera.multi_planar_capture),
    }
}

fn resolve_camera(source: &VideoSourceId) -> Result<LinuxCameraDeviceInfo, VideoIoError> {
    let cameras =
        discover_v4l2_cameras().map_err(|error| VideoIoError::Adapter(error.to_string()))?;
    let selected = match source {
        VideoSourceId::DefaultCamera => cameras.into_iter().find(|camera| {
            matches!(camera.access, LinuxCameraDeviceAccess::Available)
                && camera.streaming_io
                && (camera.single_planar_capture || camera.multi_planar_capture)
        }),
        VideoSourceId::Camera(id) => cameras.into_iter().find(|camera| {
            camera.stable_id.as_deref() == Some(id.as_str())
                || camera.path.to_string_lossy() == id.as_str()
        }),
        _ => None,
    };
    let camera = selected.ok_or_else(|| match source {
        VideoSourceId::DefaultCamera => VideoIoError::Unavailable("no available Linux V4L2 camera"),
        VideoSourceId::Camera(id) => VideoIoError::InvalidRequest(format!(
            "Linux camera {id} disappeared; refresh the camera list"
        )),
        _ => VideoIoError::InvalidRequest("requested source is not a camera".into()),
    })?;
    if !matches!(camera.access, LinuxCameraDeviceAccess::Available) {
        return Err(VideoIoError::Adapter(format!(
            "camera {} cannot be opened: {:?}",
            camera.path.display(),
            camera.access
        )));
    }
    Ok(camera)
}

fn start_camera_capture(
    camera: &LinuxCameraDeviceInfo,
    requested_fps: u32,
    queue_capacity: usize,
) -> Result<LinuxRealtimeCapture, VideoIoError> {
    let modes = camera
        .supported_modes
        .iter()
        .filter_map(|mode| parse_mode_description(mode))
        .collect::<Vec<_>>();

    // MJPEG is preferred only when the device advertises a concrete resolution
    // and interval. A resolution without interval data is not treated as a
    // 30-FPS capability. FFmpeg is an optional decode path; failure falls back
    // to the native raw V4L2 adapter below.
    let mut mjpeg_modes = modes
        .iter()
        .filter(|mode| matches!(mode.fourcc.as_str(), "MJPG" | "JPEG"))
        .filter_map(|mode| selected_capture_fps(mode, requested_fps).map(|fps| (mode, fps)))
        .filter(|(mode, _)| mode.width <= 3840 && mode.height <= 2160)
        .collect::<Vec<_>>();
    mjpeg_modes.sort_by_key(|(mode, fps)| {
        (
            if (mode.width, mode.height) == (1280, 720) {
                0
            } else {
                1
            },
            std::cmp::Reverse(mode.width.saturating_mul(mode.height)),
            fps.abs_diff(requested_fps),
        )
    });
    let mut mjpeg_failure = None;
    for (mode, capture_fps) in mjpeg_modes.into_iter().take(4) {
        match LinuxFfmpegCameraCapture::start(
            &camera.path,
            mode.width,
            mode.height,
            Some(capture_fps),
            requested_fps.min(capture_fps),
            queue_capacity,
            Some("mjpeg"),
        ) {
            Ok(capture) => return Ok(LinuxRealtimeCapture::Ffmpeg(capture)),
            Err(error) => mjpeg_failure = Some(error),
        }
    }

    let mut raw_modes = modes
        .iter()
        .filter(|mode| {
            let code = fourcc_bytes(&mode.fourcc);
            preferred_linux_v4l2_fourcc(code, &[code]).is_some()
        })
        .filter_map(|mode| selected_capture_fps(mode, requested_fps).map(|fps| (mode, fps)))
        .filter(|(mode, _)| mode.width <= 3840 && mode.height <= 2160)
        .collect::<Vec<_>>();
    raw_modes.sort_by_key(|(mode, fps)| {
        (
            if (mode.width, mode.height) == (1280, 720) {
                0
            } else {
                1
            },
            std::cmp::Reverse(mode.width.saturating_mul(mode.height)),
            fps.abs_diff(requested_fps),
        )
    });

    let mut raw_failures = Vec::new();
    for (mode, capture_fps) in raw_modes.into_iter().take(8) {
        let request = LinuxV4l2CaptureModeRequest {
            width: mode.width,
            height: mode.height,
            pixel_format: fourcc_bytes(&mode.fourcc),
            frame_rate_numerator: capture_fps,
            frame_rate_denominator: 1,
        };
        match LinuxV4l2Capture::start_with_mode(&camera.path, queue_capacity, request) {
            Ok(capture) => return Ok(LinuxRealtimeCapture::V4l2(capture)),
            Err(error) => raw_failures.push(format!(
                "{} {}x{}: {error}",
                mode.fourcc, mode.width, mode.height
            )),
        }
    }

    // Formats without a discrete advertised interval (common for virtual
    // cameras) still get the native current-mode/format-negotiation path.
    match LinuxV4l2Capture::start(&camera.path, queue_capacity) {
        Ok(capture) => return Ok(LinuxRealtimeCapture::V4l2(capture)),
        Err(error) => raw_failures.push(error.to_string()),
    }

    // Let the installed V4L2 demuxer/decoder negotiate formats outside the
    // native packing set (including compressed cameras). Accept this backend
    // only after it actually delivers its first decoded frame.
    match LinuxFfmpegCameraCapture::start_current(&camera.path, requested_fps, queue_capacity) {
        Ok(capture) => Ok(LinuxRealtimeCapture::Ffmpeg(capture)),
        Err(error) => {
            let mjpeg = mjpeg_failure
                .map(|error| format!("MJPEG: {error}; "))
                .unwrap_or_default();
            Err(VideoIoError::Adapter(format!(
                "{mjpeg}native V4L2: {}; FFmpeg camera fallback: {error}",
                raw_failures.join("; ")
            )))
        }
    }
}

#[derive(Clone, Debug)]
struct AdvertisedCameraMode {
    fourcc: String,
    width: u32,
    height: u32,
    min_fps: u32,
    max_fps: u32,
}

fn parse_mode_description(description: &str) -> Option<AdvertisedCameraMode> {
    let mut fields = description.split_whitespace();
    let fourcc = fields
        .next()?
        .trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let size = fields.next()?;
    // Stepwise V4L2 sizes include intervals queried at their minimum size.
    // Use that concrete minimum; do not pretend the whole range is one mode.
    let min_size = size.split_once("..").map_or(size, |(min_size, _)| min_size);
    let (width, height) = min_size.split_once('x')?;
    let width = width.parse().ok()?;
    let height = height.parse().ok()?;
    let interval_text = description
        .split_once("interval=")?
        .1
        .split_whitespace()
        .next()?
        .trim_end_matches('s');
    let (first, last) = match interval_text.split_once("..") {
        Some((first, last)) => (parse_interval_fps(first)?, parse_interval_fps(last)?),
        None => {
            let fps = parse_interval_fps(interval_text)?;
            (fps, fps)
        }
    };
    Some(AdvertisedCameraMode {
        fourcc: fourcc.to_owned(),
        width,
        height,
        min_fps: first.min(last),
        max_fps: first.max(last),
    })
}

fn parse_interval_fps(interval: &str) -> Option<u32> {
    let (numerator, denominator) = interval.split_once('/')?;
    let numerator: u64 = numerator.parse().ok()?;
    let denominator: u64 = denominator.parse().ok()?;
    if numerator == 0 || denominator == 0 {
        return None;
    }
    u32::try_from(denominator.div_ceil(numerator)).ok()
}

fn selected_capture_fps(mode: &AdvertisedCameraMode, requested_fps: u32) -> Option<u32> {
    if mode.max_fps == 0 || mode.min_fps == 0 || requested_fps == 0 {
        return None;
    }
    Some(requested_fps.clamp(mode.min_fps, mode.max_fps))
}

fn fourcc_bytes(fourcc: &str) -> [u8; 4] {
    let mut bytes = [0; 4];
    for (slot, value) in bytes.iter_mut().zip(fourcc.as_bytes().iter().copied()) {
        *slot = value;
    }
    bytes
}

fn negotiated_fps(mode: crate::LinuxV4l2NegotiatedMode) -> Option<u32> {
    let numerator = u64::from(mode.frame_interval_numerator?);
    let denominator = u64::from(mode.frame_interval_denominator?);
    if numerator == 0 || denominator == 0 {
        return None;
    }
    u32::try_from(denominator.div_ceil(numerator)).ok()
}

struct LinuxFfmpegCameraCapture {
    child: Option<Child>,
    frames: Arc<ArrayQueue<VideoFrame>>,
    first_frame: Option<VideoFrame>,
    failure: Arc<Mutex<Option<String>>>,
    stderr: Arc<Mutex<String>>,
    reader: Option<JoinHandle<()>>,
    stderr_reader: Option<JoinHandle<()>>,
    stopped: Arc<AtomicBool>,
    output_fps: u32,
    mode_restore: Option<V4l2ModeRestore>,
}

struct V4l2ModeRestore {
    path: PathBuf,
    format: v4l::format::Format,
    params: CaptureParameters,
    restored: bool,
}

impl V4l2ModeRestore {
    fn capture(path: &PathBuf) -> Result<Self, String> {
        let device = Device::with_path(path).map_err(|error| {
            format!("could not snapshot V4L2 mode before FFmpeg capture: {error}")
        })?;
        let format = device
            .format()
            .map_err(|error| format!("could not read original V4L2 format: {error}"))?;
        let params = device
            .params()
            .map_err(|error| format!("could not read original V4L2 frame interval: {error}"))?;
        Ok(Self {
            path: path.clone(),
            format,
            params,
            restored: false,
        })
    }

    fn restore(&mut self) -> Result<(), String> {
        if self.restored {
            return Ok(());
        }
        let device = Device::with_path(&self.path).map_err(|error| {
            format!("could not reopen V4L2 camera to restore its mode: {error}")
        })?;
        let mut failures = Vec::new();
        if let Err(error) = device.set_format(&self.format) {
            failures.push(format!("format restore failed: {error}"));
        }
        if let Err(error) = device.set_params(&self.params) {
            failures.push(format!("frame-interval restore failed: {error}"));
        }
        if failures.is_empty() {
            self.restored = true;
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }
}

impl LinuxFfmpegCameraCapture {
    fn start_current(
        path: &PathBuf,
        output_fps: u32,
        queue_capacity: usize,
    ) -> Result<Self, String> {
        let device = Device::with_path(path)
            .map_err(|error| format!("could not query camera fallback dimensions: {error}"))?;
        let format = device
            .format()
            .map_err(|error| format!("could not query camera fallback format: {error}"))?;
        drop(device);
        Self::start(
            path,
            format.width,
            format.height,
            None,
            output_fps,
            queue_capacity,
            None,
        )
    }

    fn start(
        path: &PathBuf,
        width: u32,
        height: u32,
        input_fps: Option<u32>,
        output_fps: u32,
        queue_capacity: usize,
        input_format: Option<&str>,
    ) -> Result<Self, String> {
        let mode_restore = V4l2ModeRestore::capture(path)?;
        let frame_bytes = usize::try_from(width)
            .ok()
            .and_then(|width| usize::try_from(height).ok()?.checked_mul(width))
            .and_then(|pixels| pixels.checked_mul(4))
            .filter(|bytes| *bytes > 0 && *bytes <= MAX_VIDEO_PREVIEW_PIXELS.saturating_mul(4))
            .ok_or_else(|| "camera dimensions exceed the bounded frame limit".to_owned())?;
        let format = bgra_video_format(width, height)?;
        let mut command = Command::new("ffmpeg");
        command.args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "warning",
            "-fflags",
            "nobuffer",
            "-flags",
            "low_delay",
            "-thread_queue_size",
            "1",
            "-f",
            "v4l2",
        ]);
        // Unknown compressed input may need codec headers before decoding.
        // Bound that probe while keeping the established MJPEG fast path.
        command.args([
            "-analyzeduration",
            if input_format.is_some() {
                "0"
            } else {
                "1000000"
            },
            "-probesize",
            if input_format.is_some() {
                "32"
            } else {
                "1048576"
            },
        ]);
        if let Some(input_format) = input_format {
            command.args(["-input_format", input_format]);
        }
        command.args(["-video_size", &format!("{width}x{height}")]);
        if let Some(input_fps) = input_fps {
            command.args(["-framerate", &input_fps.to_string()]);
        }
        let child = command
            .arg("-i")
            .arg(path)
            .args(["-an", "-sn", "-dn", "-threads", "1", "-vf"])
            .arg(format!("scale={width}:{height}"))
            .args([
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "bgra",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start FFmpeg camera decode: {error}"))?;

        let frames = Arc::new(ArrayQueue::new(queue_capacity.max(1)));
        let failure = Arc::new(Mutex::new(None));
        let stderr = Arc::new(Mutex::new(String::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let mut capture = Self {
            child: Some(child),
            frames: Arc::clone(&frames),
            first_frame: None,
            failure: Arc::clone(&failure),
            stderr: Arc::clone(&stderr),
            reader: None,
            stderr_reader: None,
            stopped: Arc::clone(&stopped),
            output_fps,
            mode_restore: Some(mode_restore),
        };
        let stdout = capture
            .child
            .as_mut()
            .and_then(|child| child.stdout.take())
            .ok_or_else(|| "FFmpeg camera decoder has no stdout pipe".to_owned())?;
        let stderr_pipe = capture
            .child
            .as_mut()
            .and_then(|child| child.stderr.take())
            .ok_or_else(|| "FFmpeg camera decoder has no stderr pipe".to_owned())?;
        let reader_frames = Arc::clone(&frames);
        let reader_failure = Arc::clone(&failure);
        let reader_stopped = Arc::clone(&stopped);
        let reader = thread::Builder::new()
            .name("superior-ffmpeg-camera-frames".into())
            .spawn(move || {
                let started = Instant::now();
                let mut stdout = stdout;
                let mut sequence = 0_u64;
                loop {
                    let mut pixels = vec![0_u8; frame_bytes];
                    match stdout.read_exact(&mut pixels) {
                        Ok(()) => {
                            sequence = sequence.saturating_add(1);
                            let metadata = VideoFrameMetadata {
                                sequence,
                                timestamp_ns: started.elapsed().as_nanos().min(u128::from(u64::MAX))
                                    as u64,
                                clock_domain:
                                    superiorteams_media_core::clock::TimestampClockDomain::Unknown,
                                format: format.clone(),
                            };
                            match VideoFrame::from_cpu(metadata, Arc::<[u8]>::from(pixels)) {
                                Ok(frame) => {
                                    if let Err(frame) = reader_frames.push(frame) {
                                        let _ = reader_frames.pop();
                                        if let Err(frame) = reader_frames.push(frame) {
                                            drop(frame);
                                        }
                                    }
                                }
                                Err(error) => {
                                    set_first_error(&reader_failure, error.to_string());
                                    break;
                                }
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                            if !reader_stopped.load(Ordering::Acquire) {
                                set_first_error(
                                    &reader_failure,
                                    "FFmpeg camera stream ended".into(),
                                );
                            }
                            break;
                        }
                        Err(error) => {
                            if !reader_stopped.load(Ordering::Acquire) {
                                set_first_error(
                                    &reader_failure,
                                    format!("could not read FFmpeg camera frame: {error}"),
                                );
                            }
                            break;
                        }
                    }
                }
            })
            .map_err(|error| format!("could not create FFmpeg camera reader: {error}"))?;
        capture.reader = Some(reader);
        let stderr_copy = Arc::clone(&stderr);
        let stderr_reader = thread::Builder::new()
            .name("superior-ffmpeg-camera-stderr".into())
            .spawn(move || {
                let mut stderr_pipe = stderr_pipe;
                let mut captured = Vec::with_capacity(4096);
                let mut chunk = [0_u8; 1024];
                loop {
                    match stderr_pipe.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(read) if captured.len() < 16 * 1024 => {
                            let remaining = 16 * 1024 - captured.len();
                            captured.extend_from_slice(&chunk[..read.min(remaining)]);
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                if let Ok(mut output) = stderr_copy.lock() {
                    *output = String::from_utf8_lossy(&captured).trim().to_owned();
                }
            })
            .map_err(|error| format!("could not create FFmpeg diagnostic reader: {error}"))?;
        capture.stderr_reader = Some(stderr_reader);

        let deadline = Instant::now() + CAMERA_DECODE_STARTUP_TIMEOUT;
        loop {
            if let Some(frame) = capture.frames.pop() {
                capture.first_frame = Some(frame);
                return Ok(capture);
            }
            if let Some(error) = capture
                .failure
                .lock()
                .ok()
                .and_then(|failure| failure.clone())
            {
                let detail = capture.stderr_detail();
                let _ = capture.stop();
                return Err(if detail.is_empty() {
                    error
                } else {
                    format!("{error}: {detail}")
                });
            }
            if let Some(child) = capture.child.as_mut() {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let detail = capture.stderr_detail();
                        let _ = capture.stop();
                        return Err(format!(
                            "FFmpeg camera exited during startup ({status}): {detail}"
                        ));
                    }
                    Err(error) => {
                        let _ = capture.stop();
                        return Err(format!("could not inspect FFmpeg camera process: {error}"));
                    }
                    Ok(None) => {}
                }
            }
            if Instant::now() >= deadline {
                let detail = capture.stderr_detail();
                let _ = capture.stop();
                return Err(if detail.is_empty() {
                    "FFmpeg camera did not produce a frame within five seconds".into()
                } else {
                    format!("FFmpeg camera startup timed out: {detail}")
                });
            }
            thread::sleep(CAMERA_DECODE_STARTUP_POLL);
        }
    }

    fn try_next_frame(&mut self) -> Result<Option<VideoFrame>, VideoIoError> {
        if let Some(frame) = self.first_frame.take() {
            return Ok(Some(frame));
        }
        if let Some(frame) = self.frames.pop() {
            return Ok(Some(frame));
        }
        if let Some(error) = self.failure.lock().ok().and_then(|failure| failure.clone()) {
            return Err(VideoIoError::Adapter(error));
        }
        Ok(None)
    }

    fn stderr_detail(&self) -> String {
        self.stderr
            .lock()
            .map(|stderr| stderr.clone())
            .unwrap_or_default()
    }

    fn stop(&mut self) -> Result<(), String> {
        let mut failures = Vec::new();
        if !self.stopped.swap(true, Ordering::AcqRel) {
            if let Some(mut child) = self.child.take() {
                let running = match child.try_wait() {
                    Ok(Some(_)) => false,
                    Ok(None) => true,
                    Err(error) => {
                        failures.push(format!("could not inspect FFmpeg camera: {error}"));
                        true
                    }
                };
                if running && let Err(error) = child.kill() {
                    // `kill` can race with FFmpeg exiting after `try_wait`.
                    // Always reap below; process exit closes both reader pipes.
                    failures.push(format!("could not stop FFmpeg camera: {error}"));
                }
                if let Err(error) = child.wait() {
                    failures.push(format!("could not join FFmpeg camera process: {error}"));
                }
            }
            if let Some(reader) = self.reader.take()
                && reader.join().is_err()
            {
                failures.push("FFmpeg camera frame reader panicked".into());
            }
            if let Some(reader) = self.stderr_reader.take()
                && reader.join().is_err()
            {
                failures.push("FFmpeg camera diagnostic reader panicked".into());
            }
        }
        while self.frames.pop().is_some() {}
        self.first_frame = None;
        match self.mode_restore.as_mut().map(V4l2ModeRestore::restore) {
            Some(Err(error)) => {
                failures.push(format!("could not restore original camera mode: {error}"));
            }
            Some(Ok(())) => self.mode_restore = None,
            None => {}
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }
}

impl Drop for LinuxFfmpegCameraCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(feature = "test-fault-injection")]
pub mod test_support {
    use super::*;

    pub fn start_compatibility_camera(
        path: &str,
    ) -> Result<Box<dyn VideoCaptureSession>, VideoIoError> {
        let capture = LinuxFfmpegCameraCapture::start_current(&PathBuf::from(path), 30, 1)
            .map_err(VideoIoError::Adapter)?;
        Ok(Box::new(LinuxRealtimeCaptureSession {
            capture: LinuxRealtimeCapture::Ffmpeg(capture),
            frame_interval_ns: Some(1_000_000_000 / 30),
            last_delivered_timestamp_ns: None,
        }))
    }
}

fn set_first_error(error_slot: &Mutex<Option<String>>, error: String) {
    if let Ok(mut slot) = error_slot.lock() {
        if slot.is_none() {
            *slot = Some(error);
        }
    }
}

fn bgra_video_format(width: u32, height: u32) -> Result<VideoFormat, String> {
    let row_stride = usize::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(4))
        .ok_or_else(|| "BGRA row stride overflow".to_owned())?;
    Ok(VideoFormat {
        pixel_format: PixelFormat::Bgra8,
        width,
        height,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride,
            rows: usize::try_from(height).map_err(|_| "invalid BGRA frame height".to_owned())?,
        }],
        colorimetry: Default::default(),
        bit_depth: 8,
    })
}

struct LinuxRealtimeEncoder {
    encoder: LinuxVideoEncoder,
    target_width: u32,
    target_height: u32,
    video_processor: Option<Box<dyn VideoProcessor>>,
    processing_notice: Option<String>,
    latest_processed_frame: Option<VideoFrame>,
}

impl RealtimeVideoEncoder for LinuxRealtimeEncoder {
    fn stream_config(&self) -> Option<Arc<EncodedVideoStreamConfig>> {
        self.encoder.stream_config()
    }

    fn request_keyframe(&mut self) -> Result<(), VideoIoError> {
        if self.encoder.request_keyframe() {
            Ok(())
        } else {
            Err(VideoIoError::Unavailable(
                "keyframe requests for FFmpeg hardware encoders",
            ))
        }
    }

    fn latest_processed_frame(&self) -> Option<VideoFrame> {
        self.latest_processed_frame.clone()
    }

    fn take_processing_notice(&mut self) -> Option<String> {
        self.processing_notice.take()
    }

    fn set_processing(&mut self, settings: VideoProcessingSettings) -> Result<(), VideoIoError> {
        if settings != VideoProcessingSettings::default() {
            return Err(VideoIoError::Unavailable(
                "Linux built-in video adjustments; use the native-media-effects processor",
            ));
        }
        Ok(())
    }

    fn encode(&mut self, frame: &VideoFrame) -> Result<(), VideoIoError> {
        #[cfg(debug_assertions)]
        let encode_started = std::time::Instant::now();
        let has_active_effects = self
            .video_processor
            .as_ref()
            .is_some_and(|processor| !processor.is_passthrough());
        let scaled_input = scale_frame_to_dimensions(
            frame,
            self.target_width,
            self.target_height,
            has_active_effects,
        )?;
        let processed = if let Some(processor) = self
            .video_processor
            .as_mut()
            .filter(|processor| !processor.is_passthrough())
        {
            let effect_input = cpu_frame_for_effects(&scaled_input)?;
            match processor.process(effect_input) {
                Ok(processed) => {
                    self.processing_notice = None;
                    scale_frame_to_dimensions(
                        &processed,
                        self.target_width,
                        self.target_height,
                        false,
                    )?
                }
                Err(error) => {
                    let detail = format!("Linux video effect processing failed: {error}");
                    self.processing_notice = Some(detail.clone());
                    return Err(VideoIoError::Adapter(detail));
                }
            }
        } else {
            // Preserve the native V4L2/Portal frame lease and avoid a CPU
            // conversion entirely while the effects processor is bypassed and
            // dimensions already match the encoder target.
            scaled_input
        };
        self.encoder
            .submit_video_frame(&processed)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        #[cfg(debug_assertions)]
        capture_segmentation_encoder_input(&processed, encode_started.elapsed().as_micros() as u64);
        self.latest_processed_frame = Some(processed);
        Ok(())
    }

    fn try_next_packet(&self) -> Option<superiorteams_media_core::codec::EncodedVideoPacket> {
        self.encoder.try_next_encoded_packet()
    }

    fn finish(&mut self) -> Result<(), VideoIoError> {
        self.encoder
            .finish_encoding()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn set_video_processor(
        &mut self,
        processor: Option<Box<dyn VideoProcessor>>,
    ) -> Result<(), VideoIoError> {
        self.video_processor = processor;
        self.processing_notice = None;
        Ok(())
    }
}

#[cfg(debug_assertions)]
fn capture_segmentation_encoder_input(frame: &VideoFrame, encode_total_us: u64) {
    static CAPTURED: AtomicU64 = AtomicU64::new(0);
    let Some(directory) = std::env::var_os("SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR") else {
        return;
    };
    if CAPTURED.fetch_add(1, Ordering::Relaxed) >= 30 {
        return;
    }
    let Some(bytes) = frame.cpu_bytes() else {
        return;
    };
    let directory = PathBuf::from(directory);
    if std::fs::create_dir_all(&directory).is_err() {
        return;
    }
    let meta = frame.metadata();
    let effective_fps = if encode_total_us == 0 {
        0.0
    } else {
        1_000_000.0 / encode_total_us as f64
    };
    let timing_path = directory.join("encoder-timings.csv");
    let needs_header = !timing_path.exists();
    if let Ok(mut timing) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(timing_path)
    {
        if needs_header {
            let _ = writeln!(
                timing,
                "sequence,timestamp_ns,encode_total_us,encoder_input_bytes,encode_throughput_fps"
            );
        }
        let _ = writeln!(
            timing,
            "{},{},{},{},{effective_fps:.2}",
            meta.sequence,
            meta.timestamp_ns,
            encode_total_us,
            bytes.len(),
        );
    }
    let stem = format!("{:020}-10-encoder-input", meta.sequence);
    let _ = std::fs::write(directory.join(format!("{stem}.bin")), bytes);
    let description = format!(
        "sequence={}\ntimestamp_ns={}\npixel_format={:?}\nwidth={}\nheight={}\nbit_depth={}\ncolorimetry={:?}\nplanes={:?}\n",
        meta.sequence,
        meta.timestamp_ns,
        meta.format.pixel_format,
        meta.format.width,
        meta.format.height,
        meta.format.bit_depth,
        meta.format.colorimetry,
        meta.format.planes,
    );
    let _ = std::fs::write(directory.join(format!("{stem}.meta.txt")), description);
}

/// Keep existing packed RGB frames. Normalize subsampled or leased camera
/// planes to BGRA so effects see the same pixels as the Linux preview, only
/// while effects are active. The no-effects path keeps the original frame.
fn cpu_frame_for_effects(frame: &VideoFrame) -> Result<VideoFrame, VideoIoError> {
    if frame.cpu_bytes().is_some()
        && matches!(
            frame.metadata().format.pixel_format,
            PixelFormat::Bgra8 | PixelFormat::Rgba8
        )
    {
        return Ok(frame.clone());
    }
    // Feed the effects processor the same canonical RGB pixels used by the
    // Linux preview adapter. This keeps segmentation and compositing aligned
    // across NV12/YUYV camera input and avoids interpreting those planes with
    // a different matrix, range, or chroma phase in the effects crate.
    let preview = copy_linux_frame_for_preview(frame)?;
    let format = bgra_video_format(preview.width, preview.height).map_err(VideoIoError::Adapter)?;
    let mut metadata = frame.metadata().clone();
    metadata.format = format;
    VideoFrame::from_cpu(metadata, Arc::from(preview.pixels))
        .map_err(|error| VideoIoError::Adapter(error.to_string()))
}

fn scale_frame_to_dimensions(
    frame: &VideoFrame,
    target_width: u32,
    target_height: u32,
    prefer_bgra: bool,
) -> Result<VideoFrame, VideoIoError> {
    let source_format = &frame.metadata().format;
    if source_format.width == target_width && source_format.height == target_height {
        return Ok(frame.clone());
    }
    if target_width == 0 || target_height == 0 {
        return Err(VideoIoError::InvalidRequest(
            "encoder target dimensions must be non-zero".into(),
        ));
    }
    let src_w = source_format.width as usize;
    let src_h = source_format.height as usize;
    let dst_w = target_width as usize;
    let dst_h = target_height as usize;
    if src_w == 0 || src_h == 0 {
        return Err(VideoIoError::InvalidRequest(
            "source video frame dimensions must be non-zero".into(),
        ));
    }
    if !prefer_bgra
        && source_format.pixel_format == PixelFormat::Nv12
        && dst_w.is_multiple_of(2)
        && dst_h.is_multiple_of(2)
        && src_w.is_multiple_of(2)
        && src_h.is_multiple_of(2)
    {
        let planes = frame_planes(frame)?;
        let y_src = *planes
            .planes
            .first()
            .ok_or_else(|| VideoIoError::Adapter("NV12 frame has no luma plane".into()))?;
        let uv_src = *planes
            .planes
            .get(1)
            .ok_or_else(|| VideoIoError::Adapter("NV12 frame has no chroma plane".into()))?;
        let y_stride = planes.strides[0];
        let uv_stride = planes.strides[1];
        let y_len = dst_w
            .checked_mul(dst_h)
            .ok_or_else(|| VideoIoError::InvalidRequest("scaled NV12 luma overflow".into()))?;
        let uv_len = dst_w
            .checked_mul(dst_h / 2)
            .ok_or_else(|| VideoIoError::InvalidRequest("scaled NV12 chroma overflow".into()))?;
        let mut storage = vec![0_u8; y_len + uv_len];
        let (y_dst, uv_dst) = storage.split_at_mut(y_len);
        scale_plane_bilinear_u8(y_src, y_stride, src_w, src_h, y_dst, dst_w, dst_h);
        scale_nv12_uv_bilinear(
            uv_src,
            uv_stride,
            src_w / 2,
            src_h / 2,
            uv_dst,
            dst_w / 2,
            dst_h / 2,
        );
        let mut metadata = frame.metadata().clone();
        metadata.format = VideoFormat {
            width: target_width,
            height: target_height,
            pixel_format: PixelFormat::Nv12,
            bit_depth: 8,
            colorimetry: source_format.colorimetry,
            planes: vec![
                VideoPlaneLayout {
                    row_stride: dst_w,
                    rows: dst_h,
                    offset: Some(0),
                },
                VideoPlaneLayout {
                    row_stride: dst_w,
                    rows: dst_h / 2,
                    offset: Some(y_len),
                },
            ],
        };
        return VideoFrame::from_cpu(metadata, Arc::from(storage))
            .map_err(|error| VideoIoError::Adapter(error.to_string()));
    }

    let preview = copy_linux_frame_for_preview(frame)?;
    let dst_bytes = dst_w
        .checked_mul(dst_h)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| VideoIoError::InvalidRequest("scaled BGRA buffer overflow".into()))?;
    let mut scaled = vec![0_u8; dst_bytes];
    scale_bgra_bilinear(
        &preview.pixels,
        preview.width as usize,
        preview.height as usize,
        &mut scaled,
        dst_w,
        dst_h,
    );
    let mut metadata = frame.metadata().clone();
    metadata.format =
        bgra_video_format(target_width, target_height).map_err(VideoIoError::Adapter)?;
    VideoFrame::from_cpu(metadata, Arc::from(scaled))
        .map_err(|error| VideoIoError::Adapter(error.to_string()))
}

fn scale_plane_bilinear_u8(
    src: &[u8],
    src_stride: usize,
    src_w: usize,
    src_h: usize,
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
) {
    let x_step = if dst_w > 1 {
        (((src_w - 1) as u64) << 16) / ((dst_w - 1) as u64)
    } else {
        0
    };
    let y_step = if dst_h > 1 {
        (((src_h - 1) as u64) << 16) / ((dst_h - 1) as u64)
    } else {
        0
    };
    for dy in 0..dst_h {
        let sy_fp = dy as u64 * y_step;
        let sy0 = (sy_fp >> 16) as usize;
        let sy1 = (sy0 + 1).min(src_h - 1);
        let fy = (sy_fp & 0xffff) as u32;
        let ify = 65536 - fy;
        let row0 = &src[sy0 * src_stride..sy0 * src_stride + src_w];
        let row1 = &src[sy1 * src_stride..sy1 * src_stride + src_w];
        let out_row = &mut dst[dy * dst_w..(dy + 1) * dst_w];
        for (dx, out) in out_row.iter_mut().enumerate() {
            let sx_fp = dx as u64 * x_step;
            let sx0 = (sx_fp >> 16) as usize;
            let sx1 = (sx0 + 1).min(src_w - 1);
            let fx = (sx_fp & 0xffff) as u32;
            let ifx = 65536 - fx;
            let top = (u32::from(row0[sx0]) * ifx + u32::from(row0[sx1]) * fx) >> 8;
            let bot = (u32::from(row1[sx0]) * ifx + u32::from(row1[sx1]) * fx) >> 8;
            *out = ((u64::from(top) * u64::from(ify) + u64::from(bot) * u64::from(fy)) >> 24) as u8;
        }
    }
}

fn scale_nv12_uv_bilinear(
    src: &[u8],
    src_stride: usize,
    src_w: usize,
    src_h: usize,
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
) {
    let x_step = if dst_w > 1 {
        (((src_w - 1) as u64) << 16) / ((dst_w - 1) as u64)
    } else {
        0
    };
    let y_step = if dst_h > 1 {
        (((src_h - 1) as u64) << 16) / ((dst_h - 1) as u64)
    } else {
        0
    };
    for dy in 0..dst_h {
        let sy_fp = dy as u64 * y_step;
        let sy0 = (sy_fp >> 16) as usize;
        let sy1 = (sy0 + 1).min(src_h - 1);
        let fy = (sy_fp & 0xffff) as u32;
        let ify = 65536 - fy;
        let row0 = &src[sy0 * src_stride..sy0 * src_stride + src_w * 2];
        let row1 = &src[sy1 * src_stride..sy1 * src_stride + src_w * 2];
        let out_row = &mut dst[dy * dst_w * 2..(dy + 1) * dst_w * 2];
        for dx in 0..dst_w {
            let sx_fp = dx as u64 * x_step;
            let sx0 = (sx_fp >> 16) as usize;
            let sx1 = (sx0 + 1).min(src_w - 1);
            let fx = (sx_fp & 0xffff) as u32;
            let ifx = 65536 - fx;
            for c in 0..2 {
                let top =
                    (u32::from(row0[sx0 * 2 + c]) * ifx + u32::from(row0[sx1 * 2 + c]) * fx) >> 8;
                let bot =
                    (u32::from(row1[sx0 * 2 + c]) * ifx + u32::from(row1[sx1 * 2 + c]) * fx) >> 8;
                out_row[dx * 2 + c] = ((u64::from(top) * u64::from(ify)
                    + u64::from(bot) * u64::from(fy))
                    >> 24) as u8;
            }
        }
    }
}

fn scale_bgra_bilinear(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
) {
    let x_step = if dst_w > 1 {
        (((src_w - 1) as u64) << 16) / ((dst_w - 1) as u64)
    } else {
        0
    };
    let y_step = if dst_h > 1 {
        (((src_h - 1) as u64) << 16) / ((dst_h - 1) as u64)
    } else {
        0
    };
    let src_stride = src_w * 4;
    let dst_stride = dst_w * 4;
    for dy in 0..dst_h {
        let sy_fp = dy as u64 * y_step;
        let sy0 = (sy_fp >> 16) as usize;
        let sy1 = (sy0 + 1).min(src_h - 1);
        let fy = (sy_fp & 0xffff) as u32;
        let ify = 65536 - fy;
        let row0 = &src[sy0 * src_stride..sy0 * src_stride + src_stride];
        let row1 = &src[sy1 * src_stride..sy1 * src_stride + src_stride];
        let out_row = &mut dst[dy * dst_stride..(dy + 1) * dst_stride];
        for dx in 0..dst_w {
            let sx_fp = dx as u64 * x_step;
            let sx0 = (sx_fp >> 16) as usize * 4;
            let sx1 = ((sx_fp >> 16) as usize + 1).min(src_w - 1) * 4;
            let fx = (sx_fp & 0xffff) as u32;
            let ifx = 65536 - fx;
            let dst_idx = dx * 4;
            for c in 0..4 {
                let top = (u32::from(row0[sx0 + c]) * ifx + u32::from(row0[sx1 + c]) * fx) >> 8;
                let bot = (u32::from(row1[sx0 + c]) * ifx + u32::from(row1[sx1 + c]) * fx) >> 8;
                out_row[dst_idx + c] = ((u64::from(top) * u64::from(ify)
                    + u64::from(bot) * u64::from(fy))
                    >> 24) as u8;
            }
        }
    }
}

struct LinuxRealtimeDecoder(LinuxVideoDecoder);

impl RealtimeVideoDecoder for LinuxRealtimeDecoder {
    fn decode(
        &mut self,
        packet: &superiorteams_media_core::codec::EncodedVideoPacket,
    ) -> Result<(), VideoIoError> {
        self.0
            .submit_encoded_packet(packet)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }

    fn try_next_frame(&self) -> Option<VideoFrame> {
        self.0.try_next_decoded_frame()
    }

    fn finish(&mut self) -> Result<(), VideoIoError> {
        self.0
            .finish_decoding()
            .map_err(|error| VideoIoError::Adapter(error.to_string()))
    }
}

struct LinuxPreviewProcessor;

impl VideoPreviewProcessor for LinuxPreviewProcessor {
    fn process_for_preview(
        &mut self,
        frame: &VideoFrame,
        settings: VideoProcessingSettings,
    ) -> Result<VideoPreviewFrame, VideoIoError> {
        if settings != VideoProcessingSettings::default() {
            return Err(VideoIoError::Unavailable(
                "Linux preview effects; effects run through the attached VideoProcessor",
            ));
        }
        copy_linux_frame_for_preview(frame)
    }
}

struct CpuVideoPlanes<'a> {
    planes: Vec<&'a [u8]>,
    strides: Vec<usize>,
}

fn frame_planes(frame: &VideoFrame) -> Result<CpuVideoPlanes<'_>, VideoIoError> {
    let format = &frame.metadata().format;
    if let Some(bytes) = frame.cpu_bytes() {
        let mut planes = Vec::with_capacity(format.planes.len());
        let mut strides = Vec::with_capacity(format.planes.len());
        for (index, layout) in format.planes.iter().enumerate() {
            let offset = layout.offset.ok_or_else(|| {
                VideoIoError::Adapter(format!("CPU video plane {index} has no byte offset"))
            })?;
            let length = layout
                .row_stride
                .checked_mul(layout.rows)
                .ok_or_else(|| VideoIoError::Adapter("CPU video plane size overflow".into()))?;
            let end = offset
                .checked_add(length)
                .ok_or_else(|| VideoIoError::Adapter("CPU video plane range overflow".into()))?;
            planes.push(bytes.get(offset..end).ok_or_else(|| {
                VideoIoError::Adapter(format!("CPU video plane {index} exceeds its storage"))
            })?);
            strides.push(layout.row_stride);
        }
        return Ok(CpuVideoPlanes { planes, strides });
    }

    let resource = frame.native_resource().ok_or_else(|| {
        VideoIoError::Unavailable("preview conversion for frames without CPU or native storage")
    })?;
    let native = resource.as_any();
    let mut planes = Vec::with_capacity(format.planes.len());
    let mut strides = Vec::with_capacity(format.planes.len());
    for index in 0..format.planes.len() {
        let (bytes, stride) =
            if let Some(capture) = native.downcast_ref::<LinuxV4l2NativeVideoFrame>() {
                (capture.plane_bytes(index), capture.plane_row_stride(index))
            } else if let Some(capture) = native.downcast_ref::<LinuxPipeWireNativeVideoFrame>() {
                (capture.plane_bytes(index), capture.plane_row_stride(index))
            } else if let Some(capture) = native.downcast_ref::<LinuxPortalNativeVideoFrame>() {
                (capture.plane_bytes(index), capture.plane_row_stride(index))
            } else if native
                .downcast_ref::<LinuxVulkanDmaBufVideoFrame>()
                .is_some()
            {
                return Err(VideoIoError::Unavailable(
                    "CPU preview copy for Vulkan DMA-BUF frames",
                ));
            } else {
                return Err(VideoIoError::Unavailable(
                    "preview conversion for this Linux native frame",
                ));
            };
        let bytes = bytes.ok_or(VideoIoError::Unavailable(
            "CPU preview copy for unmapped DMA-BUF frames",
        ))?;
        let stride = stride.unwrap_or(format.planes[index].row_stride);
        let required = stride
            .checked_mul(format.planes[index].rows)
            .ok_or_else(|| VideoIoError::Adapter("native video plane size overflow".into()))?;
        if bytes.len() < required {
            return Err(VideoIoError::Adapter(format!(
                "native video plane {index} has {} bytes, requires {required}",
                bytes.len()
            )));
        }
        planes.push(&bytes[..required]);
        strides.push(stride);
    }
    Ok(CpuVideoPlanes { planes, strides })
}

fn copy_linux_frame_for_preview(frame: &VideoFrame) -> Result<VideoPreviewFrame, VideoIoError> {
    let metadata = frame.metadata();
    let format = &metadata.format;
    let width = format.width;
    let height = format.height;
    let pixels = video_preview_pixels(width, height).ok_or_else(|| {
        VideoIoError::InvalidRequest(format!(
            "preview dimensions {width}x{height} exceed the {MAX_VIDEO_PREVIEW_PIXELS} pixel limit"
        ))
    })?;
    let planes = frame_planes(frame)?;
    let mut output = vec![
        0_u8;
        pixels.checked_mul(4).ok_or_else(|| {
            VideoIoError::InvalidRequest("preview buffer size overflow".into())
        })?
    ];
    match format.pixel_format {
        PixelFormat::Bgra8 | PixelFormat::Rgba8 => {
            let source = planes
                .planes
                .first()
                .ok_or_else(|| VideoIoError::Adapter("packed video frame has no plane".into()))?;
            let source_stride = planes.strides[0];
            let row_bytes = (width as usize)
                .checked_mul(4)
                .ok_or_else(|| VideoIoError::InvalidRequest("preview row size overflow".into()))?;
            for row in 0..height as usize {
                let src = row * source_stride;
                let dst = row * row_bytes;
                if format.pixel_format == PixelFormat::Bgra8 {
                    output[dst..dst + row_bytes].copy_from_slice(&source[src..src + row_bytes]);
                } else {
                    for col in 0..width as usize {
                        let p = src + col * 4;
                        let q = dst + col * 4;
                        output[q] = source[p + 2];
                        output[q + 1] = source[p + 1];
                        output[q + 2] = source[p];
                        output[q + 3] = source[p + 3];
                    }
                }
            }
        }
        PixelFormat::Nv12 | PixelFormat::P010 | PixelFormat::Yuyv | PixelFormat::Gray8 => {
            convert_yuv_to_bgra(format, &planes, &mut output)?;
        }
        PixelFormat::Rgba16Float => {
            return Err(VideoIoError::Unavailable("Rgba16Float preview conversion"));
        }
    }
    Ok(VideoPreviewFrame {
        format: VideoPreviewPixelFormat::Bgra8,
        width,
        height,
        chroma_width: 0,
        chroma_height: 0,
        pixels: output,
    })
}

fn convert_yuv_to_bgra(
    format: &VideoFormat,
    planes: &CpuVideoPlanes<'_>,
    output: &mut [u8],
) -> Result<(), VideoIoError> {
    let width = format.width as usize;
    let height = format.height as usize;
    let limited = format.colorimetry.range != ColorRange::Full;
    let bt709 = format.colorimetry.matrix == MatrixCoefficients::Bt709
        || (format.colorimetry.matrix == MatrixCoefficients::Unknown && height >= 720);
    let (rv, gu, gv, bu) = if bt709 {
        (1.5748_f32, -0.1873_f32, -0.4681_f32, 1.8556_f32)
    } else {
        (1.402_f32, -0.3441_f32, -0.7141_f32, 1.772_f32)
    };
    let plane0 = *planes
        .planes
        .first()
        .ok_or_else(|| VideoIoError::Adapter("YUV frame has no luma plane".into()))?;
    let stride0 = planes.strides[0];
    let plane1 = planes.planes.get(1).copied();
    let stride1 = planes.strides.get(1).copied().unwrap_or_default();
    if format.pixel_format == PixelFormat::Nv12 {
        let uv_plane =
            plane1.ok_or_else(|| VideoIoError::Adapter("NV12 frame has no chroma plane".into()))?;
        convert_nv12_to_bgra_fast(
            plane0, stride0, uv_plane, stride1, width, height, limited, bt709, output,
        );
        return Ok(());
    }
    for y in 0..height {
        for x in 0..width {
            let (luma, u, v, depth10) = match format.pixel_format {
                PixelFormat::Nv12 => {
                    let uv = plane1.ok_or_else(|| {
                        VideoIoError::Adapter("NV12 frame has no chroma plane".into())
                    })?;
                    let chroma = (y / 2) * stride1 + (x / 2) * 2;
                    (
                        f32::from(plane0[y * stride0 + x]),
                        f32::from(uv[chroma]),
                        f32::from(uv[chroma + 1]),
                        false,
                    )
                }
                PixelFormat::P010 => {
                    let uv = plane1.ok_or_else(|| {
                        VideoIoError::Adapter("P010 frame has no chroma plane".into())
                    })?;
                    let y_index = y * stride0 + x * 2;
                    let chroma = (y / 2) * stride1 + (x / 2) * 4;
                    let y10 = u16::from_le_bytes([plane0[y_index], plane0[y_index + 1]]) >> 6;
                    let u10 = u16::from_le_bytes([uv[chroma], uv[chroma + 1]]) >> 6;
                    let v10 = u16::from_le_bytes([uv[chroma + 2], uv[chroma + 3]]) >> 6;
                    (f32::from(y10), f32::from(u10), f32::from(v10), true)
                }
                PixelFormat::Yuyv => {
                    let pair = y * stride0 + (x / 2) * 4;
                    let y_index = pair + (x % 2) * 2;
                    (
                        f32::from(plane0[y_index]),
                        f32::from(plane0[pair + 1]),
                        f32::from(plane0[pair + 3]),
                        false,
                    )
                }
                PixelFormat::Gray8 => {
                    let gray = f32::from(plane0[y * stride0 + x]);
                    (gray, 128.0, 128.0, false)
                }
                _ => return Err(VideoIoError::Unavailable("YUV preview conversion")),
            };
            let (luma, u, v) = if depth10 {
                let y = if limited {
                    (luma - 64.0) * (255.0 / 876.0)
                } else {
                    luma * (255.0 / 1023.0)
                };
                let u = if limited {
                    (u - 512.0) * (255.0 / 896.0)
                } else {
                    u * (255.0 / 1023.0) - 128.0
                };
                let v = if limited {
                    (v - 512.0) * (255.0 / 896.0)
                } else {
                    v * (255.0 / 1023.0) - 128.0
                };
                (y, u, v)
            } else {
                let y = if limited {
                    (luma - 16.0) * (255.0 / 219.0)
                } else {
                    luma
                };
                (y, u - 128.0, v - 128.0)
            };
            let r = (luma + rv * v).round().clamp(0.0, 255.0) as u8;
            let g = (luma + gu * u + gv * v).round().clamp(0.0, 255.0) as u8;
            let b = (luma + bu * u).round().clamp(0.0, 255.0) as u8;
            let output_index = (y * width + x) * 4;
            output[output_index] = b;
            output[output_index + 1] = g;
            output[output_index + 2] = r;
            output[output_index + 3] = 255;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn convert_nv12_to_bgra_fast(
    y_plane: &[u8],
    y_stride: usize,
    uv_plane: &[u8],
    uv_stride: usize,
    width: usize,
    height: usize,
    limited: bool,
    bt709: bool,
    output: &mut [u8],
) {
    // Fixed-point (Q10, scale = 1024) coefficients matching BT.709 / BT.601
    // and limited (16..235) vs full (0..255) range.
    let (y_mul, y_off, rv, gu, gv, bu) = if bt709 {
        if limited {
            (1192_i32, 16_i32, 1613_i32, -192_i32, -479_i32, 1900_i32)
        } else {
            (1024_i32, 0_i32, 1613_i32, -192_i32, -479_i32, 1900_i32)
        }
    } else if limited {
        (1192_i32, 16_i32, 1436_i32, -352_i32, -731_i32, 1815_i32)
    } else {
        (1024_i32, 0_i32, 1436_i32, -352_i32, -731_i32, 1815_i32)
    };
    let row_bytes = width * 4;
    for y in 0..height {
        let y_row = &y_plane[y * y_stride..y * y_stride + width];
        let uv_row = &uv_plane[(y / 2) * uv_stride..];
        let out_row = &mut output[y * row_bytes..(y + 1) * row_bytes];
        let pairs = width / 2;
        for pair in 0..pairs {
            let u = i32::from(uv_row[pair * 2]) - 128;
            let v = i32::from(uv_row[pair * 2 + 1]) - 128;
            let r_delta = rv * v;
            let g_delta = gu * u + gv * v;
            let b_delta = bu * u;

            let y0 = (i32::from(y_row[pair * 2]) - y_off).max(0) * y_mul;
            let o0 = pair * 8;
            out_row[o0] = ((y0 + b_delta + 512) >> 10).clamp(0, 255) as u8;
            out_row[o0 + 1] = ((y0 + g_delta + 512) >> 10).clamp(0, 255) as u8;
            out_row[o0 + 2] = ((y0 + r_delta + 512) >> 10).clamp(0, 255) as u8;
            out_row[o0 + 3] = 255;

            let y1 = (i32::from(y_row[pair * 2 + 1]) - y_off).max(0) * y_mul;
            out_row[o0 + 4] = ((y1 + b_delta + 512) >> 10).clamp(0, 255) as u8;
            out_row[o0 + 5] = ((y1 + g_delta + 512) >> 10).clamp(0, 255) as u8;
            out_row[o0 + 6] = ((y1 + r_delta + 512) >> 10).clamp(0, 255) as u8;
            out_row[o0 + 7] = 255;
        }
        if !width.is_multiple_of(2) {
            let x = width - 1;
            let u = i32::from(uv_row[(x / 2) * 2]) - 128;
            let v = i32::from(uv_row[(x / 2) * 2 + 1]) - 128;
            let luma = (i32::from(y_row[x]) - y_off).max(0) * y_mul;
            let o = x * 4;
            out_row[o] = ((luma + bu * u + 512) >> 10).clamp(0, 255) as u8;
            out_row[o + 1] = ((luma + gu * u + gv * v + 512) >> 10).clamp(0, 255) as u8;
            out_row[o + 2] = ((luma + rv * v + 512) >> 10).clamp(0, 255) as u8;
            out_row[o + 3] = 255;
        }
    }
}
