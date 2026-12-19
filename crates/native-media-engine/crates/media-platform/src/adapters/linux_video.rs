//! Linux realtime camera, screen and codec bridge for the platform-neutral
//! `VideoIoPort` contract.
//!
//! Camera capture prefers a supported MJPEG mode when FFmpeg is available,
//! then decodes it to an owned BGRA frame. V4L2 raw capture remains the native
//! fallback. Screen capture always goes through the XDG ScreenCast portal so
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
    start_portal_screen_capture,
};

const PORTAL_PICKER_DISPLAY_SOURCE_ID: u32 = 0;
const PORTAL_PICKER_WINDOW_SOURCE_ID: u32 = 1;
const MJPEG_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const MJPEG_STARTUP_POLL: Duration = Duration::from_millis(4);

enum LinuxRealtimeCapture {
    V4l2(LinuxV4l2Capture),
    Mjpeg(LinuxFfmpegMjpegCapture),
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
                LinuxRealtimeCapture::Mjpeg(capture) => capture.try_next_frame()?,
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
            LinuxRealtimeCapture::Mjpeg(capture) => capture.stop().map_err(VideoIoError::Adapter),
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
            LinuxRealtimeCapture::Mjpeg(capture) => {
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
        let encoder = self
            .open_video_encoder(LinuxVideoEncoderRequest {
                config,
                packet_queue_capacity,
                max_packet_bytes,
            })
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
        Ok(Box::new(LinuxRealtimeEncoder {
            encoder,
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
    if let Some((mode, capture_fps)) = mjpeg_modes.first().copied() {
        match LinuxFfmpegMjpegCapture::start(
            &camera.path,
            mode.width,
            mode.height,
            capture_fps,
            requested_fps.min(capture_fps),
            queue_capacity,
        ) {
            Ok(capture) => return Ok(LinuxRealtimeCapture::Mjpeg(capture)),
            Err(error) => mjpeg_failure = Some(error),
        }
    }

    let mut raw_modes = modes
        .iter()
        .filter(|mode| matches!(mode.fourcc.as_str(), "NV12" | "P010" | "YUYV" | "GREY"))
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

    if let Some((mode, capture_fps)) = raw_modes.first().copied() {
        let request = LinuxV4l2CaptureModeRequest {
            width: mode.width,
            height: mode.height,
            pixel_format: fourcc_bytes(&mode.fourcc),
            frame_rate_numerator: 1,
            frame_rate_denominator: capture_fps,
        };
        match LinuxV4l2Capture::start_with_mode(&camera.path, queue_capacity, request) {
            Ok(capture) => return Ok(LinuxRealtimeCapture::V4l2(capture)),
            Err(error) => {
                let detail = match mjpeg_failure {
                    Some(mjpeg_error) => {
                        format!("MJPEG mode failed ({mjpeg_error}); raw V4L2 mode failed ({error})")
                    }
                    None => error.to_string(),
                };
                return Err(VideoIoError::Adapter(detail));
            }
        }
    }

    LinuxV4l2Capture::start(&camera.path, queue_capacity)
        .map(LinuxRealtimeCapture::V4l2)
        .map_err(|error| {
            let detail = match mjpeg_failure {
                Some(mjpeg_error) => format!(
                    "MJPEG mode failed ({mjpeg_error}); native raw V4L2 fallback failed ({error})"
                ),
                None => error.to_string(),
            };
            VideoIoError::Adapter(detail)
        })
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

struct LinuxFfmpegMjpegCapture {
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
            format!("could not snapshot V4L2 mode before MJPEG capture: {error}")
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

impl LinuxFfmpegMjpegCapture {
    fn start(
        path: &PathBuf,
        width: u32,
        height: u32,
        input_fps: u32,
        output_fps: u32,
        queue_capacity: usize,
    ) -> Result<Self, String> {
        let mode_restore = V4l2ModeRestore::capture(path)?;
        let frame_bytes = usize::try_from(width)
            .ok()
            .and_then(|width| usize::try_from(height).ok()?.checked_mul(width))
            .and_then(|pixels| pixels.checked_mul(4))
            .filter(|bytes| *bytes > 0 && *bytes <= MAX_VIDEO_PREVIEW_PIXELS.saturating_mul(4))
            .ok_or_else(|| "MJPEG camera dimensions exceed the bounded frame limit".to_owned())?;
        let format = bgra_video_format(width, height)?;
        let child = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "warning",
                "-fflags",
                "nobuffer",
                "-flags",
                "low_delay",
                "-analyzeduration",
                "0",
                "-probesize",
                "32",
                "-thread_queue_size",
                "1",
                "-f",
                "v4l2",
                "-input_format",
                "mjpeg",
                "-video_size",
            ])
            .arg(format!("{width}x{height}"))
            .args(["-framerate"])
            .arg(input_fps.to_string())
            .arg("-i")
            .arg(path)
            .args([
                "-an",
                "-sn",
                "-dn",
                "-threads",
                "1",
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
            .map_err(|error| format!("could not start FFmpeg MJPEG camera decode: {error}"))?;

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
            .ok_or_else(|| "FFmpeg MJPEG decoder has no stdout pipe".to_owned())?;
        let stderr_pipe = capture
            .child
            .as_mut()
            .and_then(|child| child.stderr.take())
            .ok_or_else(|| "FFmpeg MJPEG decoder has no stderr pipe".to_owned())?;
        let reader_frames = Arc::clone(&frames);
        let reader_failure = Arc::clone(&failure);
        let reader_stopped = Arc::clone(&stopped);
        let reader = thread::Builder::new()
            .name("superior-mjpeg-camera-frames".into())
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
                                    "FFmpeg MJPEG camera stream ended".into(),
                                );
                            }
                            break;
                        }
                        Err(error) => {
                            if !reader_stopped.load(Ordering::Acquire) {
                                set_first_error(
                                    &reader_failure,
                                    format!("could not read FFmpeg MJPEG frame: {error}"),
                                );
                            }
                            break;
                        }
                    }
                }
            })
            .map_err(|error| format!("could not create FFmpeg MJPEG reader: {error}"))?;
        capture.reader = Some(reader);
        let stderr_copy = Arc::clone(&stderr);
        let stderr_reader = thread::Builder::new()
            .name("superior-mjpeg-camera-stderr".into())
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

        let deadline = Instant::now() + MJPEG_STARTUP_TIMEOUT;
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
                            "FFmpeg MJPEG camera exited during startup ({status}): {detail}"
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
                    "FFmpeg MJPEG camera did not produce a frame within five seconds".into()
                } else {
                    format!("FFmpeg MJPEG camera startup timed out: {detail}")
                });
            }
            thread::sleep(MJPEG_STARTUP_POLL);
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
                failures.push("FFmpeg MJPEG frame reader panicked".into());
            }
            if let Some(reader) = self.stderr_reader.take()
                && reader.join().is_err()
            {
                failures.push("FFmpeg MJPEG diagnostic reader panicked".into());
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

impl Drop for LinuxFfmpegMjpegCapture {
    fn drop(&mut self) {
        let _ = self.stop();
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
        let processed = if let Some(processor) = self
            .video_processor
            .as_mut()
            .filter(|processor| !processor.is_passthrough())
        {
            let effect_input = cpu_frame_for_effects(frame)?;
            match processor.process(effect_input) {
                Ok(processed) => {
                    self.processing_notice = None;
                    processed
                }
                Err(error) => {
                    let detail = format!("Linux video effect processing failed: {error}");
                    self.processing_notice = Some(detail.clone());
                    return Err(VideoIoError::Adapter(detail));
                }
            }
        } else {
            // Preserve the native V4L2/Portal frame lease and avoid a CPU
            // conversion entirely while the effects processor is bypassed.
            frame.clone()
        };
        self.encoder
            .submit_video_frame(&processed)
            .map_err(|error| VideoIoError::Adapter(error.to_string()))?;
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

/// Neural segmentation adapters consume CPU pixels. Camera and portal sources
/// may instead expose a leased native frame, so copy those mapped planes into
/// a bounded BGRA frame only while effects are active. The no-effects path
/// keeps the original native frame and its zero-copy codec route.
fn cpu_frame_for_effects(frame: &VideoFrame) -> Result<VideoFrame, VideoIoError> {
    if frame.cpu_bytes().is_some() {
        return Ok(frame.clone());
    }
    let preview = copy_linux_frame_for_preview(frame)?;
    let format = bgra_video_format(preview.width, preview.height).map_err(VideoIoError::Adapter)?;
    let mut metadata = frame.metadata().clone();
    metadata.format = format;
    VideoFrame::from_cpu(metadata, Arc::from(preview.pixels))
        .map_err(|error| VideoIoError::Adapter(error.to_string()))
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
