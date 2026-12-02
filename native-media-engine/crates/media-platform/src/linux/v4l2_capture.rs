//! Single-planar V4L2 camera streaming.
//!
//! V4L2 MMAP buffers are borrowed from the driver only until the next dequeue.
//! This adapter copies each accepted frame into a bounded, owned CPU allocation
//! and counts those bytes. It does not claim DMA-BUF import or a GPU path.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use superiorteams_media_core::{
    frame::{
        Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameError, VideoFrameMetadata,
        VideoPlaneLayout,
    },
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};
use v4l::{
    Device,
    buffer::{Flags as BufferFlags, Type},
    capability::Flags as DeviceFlags,
    format::{Format, FourCC},
    io::{mmap::Stream as MmapStream, traits::CaptureStream},
    video::Capture as _,
};

const MMAP_BUFFER_COUNT: u32 = 4;
const DEQUEUE_TIMEOUT: Duration = Duration::from_millis(500);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const FORMAT_PREFERENCE: [[u8; 4]; 4] = [*b"NV12", *b"P010", *b"YUYV", *b"GREY"];

/// Failure categories used in reports and tests. They preserve common Linux
/// device states without relying on localized kernel error messages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinuxV4l2FailureClass {
    PermissionDenied,
    Busy,
    Disconnected,
    Unsupported,
    Other,
}

/// Classify a V4L2 error by its stable kind/errno, not its display string.
pub fn classify_linux_v4l2_failure(
    kind: io::ErrorKind,
    raw_os_error: Option<i32>,
) -> LinuxV4l2FailureClass {
    match raw_os_error {
        Some(libc::EACCES | libc::EPERM) => LinuxV4l2FailureClass::PermissionDenied,
        Some(libc::EBUSY) => LinuxV4l2FailureClass::Busy,
        Some(libc::ENOENT | libc::ENODEV | libc::ENXIO | libc::EIO) => {
            LinuxV4l2FailureClass::Disconnected
        }
        Some(libc::EINVAL | libc::ENOTTY | libc::ENOSYS) => LinuxV4l2FailureClass::Unsupported,
        _ if kind == io::ErrorKind::PermissionDenied => LinuxV4l2FailureClass::PermissionDenied,
        _ if kind == io::ErrorKind::WouldBlock || kind == io::ErrorKind::ResourceBusy => {
            LinuxV4l2FailureClass::Busy
        }
        _ if kind == io::ErrorKind::NotConnected || kind == io::ErrorKind::BrokenPipe => {
            LinuxV4l2FailureClass::Disconnected
        }
        _ if kind == io::ErrorKind::NotFound => LinuxV4l2FailureClass::Disconnected,
        _ => LinuxV4l2FailureClass::Other,
    }
}

/// Prefer the current format when it is supported by the engine. Otherwise,
/// choose the first supported raw format in the adapter's fixed preference
/// order. Compressed/unknown formats are never selected implicitly.
pub fn preferred_linux_v4l2_fourcc(current: [u8; 4], supported: &[[u8; 4]]) -> Option<[u8; 4]> {
    if supported.contains(&current) && is_supported_fourcc(current) {
        return Some(current);
    }
    FORMAT_PREFERENCE
        .into_iter()
        .find(|candidate| supported.contains(candidate))
}

/// Convert a single-planar V4L2 pixel format into the core's explicit plane
/// layout. `bytes_per_line` is the driver's reported stride; zero uses the
/// format minimum, while a too-small non-zero stride is rejected.
pub fn linux_v4l2_video_format(
    fourcc: [u8; 4],
    width: u32,
    height: u32,
    bytes_per_line: u32,
) -> Result<VideoFormat, LinuxV4l2CaptureError> {
    let pixel_format = match &fourcc {
        b"YUYV" => PixelFormat::Yuyv,
        b"NV12" => PixelFormat::Nv12,
        b"P010" => PixelFormat::P010,
        b"GREY" => PixelFormat::Gray8,
        _ => {
            return Err(LinuxV4l2CaptureError::UnsupportedPixelFormat(
                fourcc_string(fourcc),
            ));
        }
    };
    if width == 0 || height == 0 {
        return Err(LinuxV4l2CaptureError::InvalidFrameFormat(
            VideoFrameError::EmptyDimensions,
        ));
    }

    let bytes_per_pixel = match pixel_format {
        PixelFormat::Yuyv => 2_usize,
        PixelFormat::P010 => 2,
        PixelFormat::Bgra8 | PixelFormat::Rgba8 => 4,
        PixelFormat::Rgba16Float => 8,
        PixelFormat::Nv12 | PixelFormat::Gray8 => 1,
    };
    let minimum_stride = usize::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(bytes_per_pixel))
        .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    let row_stride = if bytes_per_line == 0 {
        minimum_stride
    } else {
        usize::try_from(bytes_per_line).map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?
    };

    let height = usize::try_from(height).map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    let planes = match pixel_format {
        PixelFormat::Nv12 | PixelFormat::P010 => {
            let chroma_offset = row_stride
                .checked_mul(height)
                .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
            vec![
                VideoPlaneLayout {
                    offset: Some(0),
                    row_stride,
                    rows: height,
                },
                VideoPlaneLayout {
                    offset: Some(chroma_offset),
                    row_stride,
                    rows: height / 2 + height % 2,
                },
            ]
        }
        _ => vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride,
            rows: height,
        }],
    };
    let video_format = VideoFormat {
        pixel_format,
        width,
        height: u32::try_from(height).map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?,
        planes,
        colorimetry: Colorimetry::default(),
        bit_depth: if pixel_format == PixelFormat::P010 {
            10
        } else {
            8
        },
    };
    video_format
        .validate(None)
        .map_err(LinuxV4l2CaptureError::InvalidFrameFormat)?;
    Ok(video_format)
}

fn is_supported_fourcc(fourcc: [u8; 4]) -> bool {
    FORMAT_PREFERENCE.contains(&fourcc)
}

fn fourcc_string(fourcc: [u8; 4]) -> String {
    String::from_utf8_lossy(&fourcc).into_owned()
}

/// Active V4L2 capture. Frames are owned CPU buffers copied from temporary
/// MMAP spans into a bounded queue.
pub struct LinuxV4l2Capture {
    path: PathBuf,
    format: VideoFormat,
    frames: Arc<VideoFrameQueue>,
    metrics: Arc<CaptureStats>,
    stop_sender: Option<SyncSender<()>>,
    worker: Option<JoinHandle<Result<(), LinuxV4l2CaptureError>>>,
}

impl LinuxV4l2Capture {
    /// Start a raw single-planar V4L2 stream. If the device's current
    /// pixelformat is unsupported, negotiate a supported raw format while
    /// preserving its current dimensions where the driver allows it.
    pub fn start(
        path: impl AsRef<Path>,
        queue_capacity: usize,
    ) -> Result<Self, LinuxV4l2CaptureError> {
        let path = path.as_ref().to_path_buf();
        let frames =
            Arc::new(VideoFrameQueue::new(queue_capacity).map_err(LinuxV4l2CaptureError::Queue)?);
        let metrics = Arc::new(CaptureStats::default());
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let (stop_sender, stop_receiver) = mpsc::sync_channel(1);
        let worker_frames = Arc::clone(&frames);
        let worker_metrics = Arc::clone(&metrics);
        let worker_path = path.clone();
        let worker = thread::Builder::new()
            .name("superiorteams-v4l2-camera".to_owned())
            .spawn(move || {
                capture_worker(
                    worker_path,
                    worker_frames,
                    worker_metrics,
                    stop_receiver,
                    ready_sender,
                )
            })
            .map_err(|error| LinuxV4l2CaptureError::WorkerStart(error.to_string()))?;

        match ready_receiver.recv_timeout(STARTUP_TIMEOUT) {
            Ok(Ok(format)) => Ok(Self {
                path,
                format,
                frames,
                metrics,
                stop_sender: Some(stop_sender),
                worker: Some(worker),
            }),
            Ok(Err(error)) => {
                let _ = worker.join();
                Err(error)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                drop(stop_sender);
                drop(worker);
                Err(LinuxV4l2CaptureError::StartupTimeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = worker.join();
                Err(LinuxV4l2CaptureError::WorkerStoppedBeforeReady)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn format(&self) -> &VideoFormat {
        &self.format
    }

    pub fn try_next_frame(&self) -> Option<VideoFrame> {
        self.frames.try_pop()
    }

    pub fn metrics(&self) -> LinuxV4l2CaptureMetrics {
        LinuxV4l2CaptureMetrics {
            frames_received: self.metrics.frames_received.load(Ordering::Relaxed),
            frames_rejected: self.metrics.frames_rejected.load(Ordering::Relaxed),
            owned_cpu_copy_bytes: self.metrics.owned_cpu_copy_bytes.load(Ordering::Relaxed),
            driver_monotonic_timestamps: self
                .metrics
                .driver_monotonic_timestamps
                .load(Ordering::Relaxed),
            fallback_timestamps: self.metrics.fallback_timestamps.load(Ordering::Relaxed),
            queue: self.frames.metrics(),
        }
    }

    /// Stop the device stream and join its capture worker. Calling it more
    /// than once is safe.
    pub fn stop(&mut self) -> Result<(), LinuxV4l2CaptureError> {
        if let Some(sender) = self.stop_sender.take() {
            let _ = sender.send(());
        }
        match self.worker.take() {
            Some(worker) => worker
                .join()
                .map_err(|_| LinuxV4l2CaptureError::WorkerPanicked)?,
            None => Ok(()),
        }
    }
}

impl Drop for LinuxV4l2Capture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LinuxV4l2CaptureMetrics {
    pub frames_received: u64,
    pub frames_rejected: u64,
    /// Bytes copied from borrowed V4L2 MMAP frames into owned CPU frame storage.
    pub owned_cpu_copy_bytes: u64,
    pub driver_monotonic_timestamps: u64,
    pub fallback_timestamps: u64,
    pub queue: VideoFrameQueueMetrics,
}

#[derive(Default)]
struct CaptureStats {
    frames_received: AtomicU64,
    frames_rejected: AtomicU64,
    owned_cpu_copy_bytes: AtomicU64,
    driver_monotonic_timestamps: AtomicU64,
    fallback_timestamps: AtomicU64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinuxV4l2CaptureError {
    Queue(VideoFrameQueueError),
    DeviceOpen {
        path: String,
        class: LinuxV4l2FailureClass,
        reason: String,
    },
    DeviceQuery(String),
    NotCaptureDevice,
    MultiPlanarNotSupported,
    StreamingIoNotSupported,
    FormatQuery(String),
    FormatNegotiation(String),
    UnsupportedPixelFormat(String),
    InvalidFrameFormat(VideoFrameError),
    FrameLayoutOverflow,
    CorruptDriverFrame,
    FrameBufferTruncated {
        required: usize,
        actual: usize,
    },
    DeviceBusy {
        operation: &'static str,
        reason: String,
    },
    PermissionDenied {
        operation: &'static str,
        reason: String,
    },
    DeviceDisconnected {
        operation: &'static str,
        reason: String,
    },
    UnsupportedOperation {
        operation: &'static str,
        reason: String,
    },
    Io {
        operation: &'static str,
        reason: String,
    },
    Timeout,
    WorkerStart(String),
    WorkerPanicked,
    WorkerStoppedBeforeReady,
    StartupTimeout,
}

impl std::fmt::Display for LinuxV4l2CaptureError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Queue(error) => write!(formatter, "cannot create V4L2 frame queue: {error}"),
            Self::DeviceOpen { path, class, reason } => {
                write!(formatter, "cannot open V4L2 device {path} ({class:?}): {reason}")
            }
            Self::DeviceQuery(reason) => write!(formatter, "V4L2 device query failed: {reason}"),
            Self::NotCaptureDevice => formatter.write_str("V4L2 node is not a video capture device"),
            Self::MultiPlanarNotSupported => formatter.write_str(
                "V4L2 multi-planar capture is advertised but this adapter supports single-planar capture only",
            ),
            Self::StreamingIoNotSupported => formatter.write_str(
                "V4L2 device does not advertise streaming I/O required for MMAP capture",
            ),
            Self::FormatQuery(reason) => write!(formatter, "V4L2 format query failed: {reason}"),
            Self::FormatNegotiation(reason) => write!(formatter, "V4L2 format negotiation failed: {reason}"),
            Self::UnsupportedPixelFormat(format) => {
                write!(formatter, "V4L2 pixel format {format} is unsupported by the current raw-frame adapter")
            }
            Self::InvalidFrameFormat(error) => write!(formatter, "invalid V4L2 frame layout: {error}"),
            Self::FrameLayoutOverflow => formatter.write_str("V4L2 frame layout exceeds addressable memory"),
            Self::CorruptDriverFrame => formatter.write_str("V4L2 driver marked the captured frame as corrupted"),
            Self::FrameBufferTruncated { required, actual } => write!(
                formatter,
                "V4L2 frame buffer is truncated: layout needs {required} bytes but driver supplied {actual}"
            ),
            Self::DeviceBusy { operation, reason } => write!(formatter, "V4L2 device busy during {operation}: {reason}"),
            Self::PermissionDenied { operation, reason } => write!(formatter, "permission denied during V4L2 {operation}: {reason}"),
            Self::DeviceDisconnected { operation, reason } => write!(formatter, "V4L2 device disconnected during {operation}: {reason}"),
            Self::UnsupportedOperation { operation, reason } => write!(formatter, "V4L2 does not support {operation}: {reason}"),
            Self::Io { operation, reason } => write!(formatter, "V4L2 I/O failed during {operation}: {reason}"),
            Self::Timeout => formatter.write_str("timed out waiting for a V4L2 frame"),
            Self::WorkerStart(reason) => write!(formatter, "could not start V4L2 worker: {reason}"),
            Self::WorkerPanicked => formatter.write_str("V4L2 worker panicked"),
            Self::WorkerStoppedBeforeReady => formatter.write_str("V4L2 worker stopped before the stream became ready"),
            Self::StartupTimeout => formatter.write_str("V4L2 camera startup exceeded 10 seconds"),
        }
    }
}

impl std::error::Error for LinuxV4l2CaptureError {}

fn capture_worker(
    path: PathBuf,
    frames: Arc<VideoFrameQueue>,
    metrics: Arc<CaptureStats>,
    stop_receiver: Receiver<()>,
    ready_sender: SyncSender<Result<VideoFormat, LinuxV4l2CaptureError>>,
) -> Result<(), LinuxV4l2CaptureError> {
    let device = match Device::with_path(&path) {
        Ok(device) => device,
        Err(error) => {
            let capture_error = LinuxV4l2CaptureError::DeviceOpen {
                path: path.display().to_string(),
                class: classify_linux_v4l2_failure(error.kind(), error.raw_os_error()),
                reason: error.to_string(),
            };
            let _ = ready_sender.send(Err(capture_error.clone()));
            return Err(capture_error);
        }
    };
    let capabilities = match device.query_caps() {
        Ok(capabilities) => capabilities,
        Err(error) => {
            let capture_error = map_io_error("device capability query", error);
            let _ = ready_sender.send(Err(capture_error.clone()));
            return Err(capture_error);
        }
    };
    if capabilities
        .capabilities
        .contains(DeviceFlags::VIDEO_CAPTURE_MPLANE)
        && !capabilities
            .capabilities
            .contains(DeviceFlags::VIDEO_CAPTURE)
    {
        let error = LinuxV4l2CaptureError::MultiPlanarNotSupported;
        let _ = ready_sender.send(Err(error.clone()));
        return Err(error);
    }
    if !capabilities
        .capabilities
        .contains(DeviceFlags::VIDEO_CAPTURE)
    {
        let error = LinuxV4l2CaptureError::NotCaptureDevice;
        let _ = ready_sender.send(Err(error.clone()));
        return Err(error);
    }
    if !capabilities.capabilities.contains(DeviceFlags::STREAMING) {
        let error = LinuxV4l2CaptureError::StreamingIoNotSupported;
        let _ = ready_sender.send(Err(error.clone()));
        return Err(error);
    }

    let current_format = match device.format() {
        Ok(format) => format,
        Err(error) => {
            let capture_error = map_io_error("current format query", error);
            let _ = ready_sender.send(Err(capture_error.clone()));
            return Err(capture_error);
        }
    };
    let selected_format = match select_capture_format(&device, current_format) {
        Ok(format) => format,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let video_format = match linux_v4l2_video_format(
        selected_format.fourcc.repr,
        selected_format.width,
        selected_format.height,
        selected_format.stride,
    ) {
        Ok(format) => format,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let mut stream = match create_mmap_stream(&device) {
        Ok(stream) => stream,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let stream_started = Instant::now();

    // `next` queues the MMAP buffers and starts streaming on first use. A
    // dequeue timeout still means the stream is initialized and can keep
    // waiting for a camera that delivers its first frame later.
    match next_owned_frame(&mut stream, &video_format, stream_started, &metrics) {
        Ok(frame) => {
            if ready_sender.send(Ok(video_format.clone())).is_err() {
                return Ok(());
            }
            enqueue_frame(&frames, &metrics, frame);
        }
        Err(LinuxV4l2CaptureError::Timeout) => {
            if ready_sender.send(Ok(video_format.clone())).is_err() {
                return Ok(());
            }
            drop(stream);
            stream = create_mmap_stream(&device)?;
        }
        Err(LinuxV4l2CaptureError::CorruptDriverFrame)
        | Err(LinuxV4l2CaptureError::FrameBufferTruncated { .. })
        | Err(LinuxV4l2CaptureError::InvalidFrameFormat(_)) => {
            metrics.frames_rejected.fetch_add(1, Ordering::Relaxed);
            if ready_sender.send(Ok(video_format.clone())).is_err() {
                return Ok(());
            }
        }
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    }

    loop {
        match stop_receiver.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => return Ok(()),
            Err(TryRecvError::Empty) => {}
        }
        match next_owned_frame(&mut stream, &video_format, stream_started, &metrics) {
            Ok(frame) => enqueue_frame(&frames, &metrics, frame),
            Err(LinuxV4l2CaptureError::Timeout) => {
                drop(stream);
                stream = create_mmap_stream(&device)?;
            }
            Err(LinuxV4l2CaptureError::CorruptDriverFrame)
            | Err(LinuxV4l2CaptureError::FrameBufferTruncated { .. })
            | Err(LinuxV4l2CaptureError::InvalidFrameFormat(_)) => {
                metrics.frames_rejected.fetch_add(1, Ordering::Relaxed);
            }
            Err(error) => return Err(error),
        }
    }
}

fn create_mmap_stream(device: &Device) -> Result<MmapStream<'_>, LinuxV4l2CaptureError> {
    let mut stream = MmapStream::with_buffers(device, Type::VideoCapture, MMAP_BUFFER_COUNT)
        .map_err(|error| map_io_error("MMAP stream setup", error))?;
    stream.set_timeout(DEQUEUE_TIMEOUT);
    Ok(stream)
}

fn select_capture_format(
    device: &Device,
    current: Format,
) -> Result<Format, LinuxV4l2CaptureError> {
    if linux_v4l2_video_format(
        current.fourcc.repr,
        current.width,
        current.height,
        current.stride,
    )
    .is_ok()
    {
        return Ok(current);
    }

    let advertised = device
        .enum_formats()
        .map_err(|error| map_io_error("pixel format enumeration", error))?;
    let codes: Vec<_> = advertised.iter().map(|format| format.fourcc.repr).collect();
    let Some(preferred) = preferred_linux_v4l2_fourcc(current.fourcc.repr, &codes) else {
        return Err(LinuxV4l2CaptureError::UnsupportedPixelFormat(
            fourcc_string(current.fourcc.repr),
        ));
    };
    let mut candidates = vec![preferred];
    for candidate in FORMAT_PREFERENCE {
        if codes.contains(&candidate) && !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    let mut last_reason = None;
    for candidate in candidates {
        if linux_v4l2_video_format(candidate, current.width, current.height, 0).is_err() {
            continue;
        }
        match device.set_format(&Format::new(
            current.width,
            current.height,
            FourCC::new(&candidate),
        )) {
            Ok(negotiated) => match linux_v4l2_video_format(
                negotiated.fourcc.repr,
                negotiated.width,
                negotiated.height,
                negotiated.stride,
            ) {
                Ok(_) => return Ok(negotiated),
                Err(error) => last_reason = Some(error.to_string()),
            },
            Err(error) => {
                let class = classify_linux_v4l2_failure(error.kind(), error.raw_os_error());
                let capture_error = map_io_error("raw pixel format negotiation", error);
                if !matches!(class, LinuxV4l2FailureClass::Unsupported) {
                    return Err(capture_error);
                }
                last_reason = Some(capture_error.to_string());
            }
        }
    }
    match last_reason {
        Some(reason) => Err(LinuxV4l2CaptureError::FormatNegotiation(reason)),
        None => Err(LinuxV4l2CaptureError::UnsupportedPixelFormat(
            fourcc_string(current.fourcc.repr),
        )),
    }
}

fn next_owned_frame(
    stream: &mut MmapStream<'_>,
    format: &VideoFormat,
    stream_started: Instant,
    metrics: &CaptureStats,
) -> Result<VideoFrame, LinuxV4l2CaptureError> {
    let (payload, metadata) = match stream.next() {
        Ok(frame) => frame,
        Err(error) => return Err(map_io_error("frame dequeue", error)),
    };
    if metadata.flags.contains(BufferFlags::ERROR) {
        return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
    }

    let bytes_used = usize::try_from(metadata.bytesused)
        .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    if bytes_used > payload.len() {
        return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
            required: bytes_used,
            actual: payload.len(),
        });
    }
    let required = format
        .planes
        .iter()
        .try_fold(0_usize, |end, plane| {
            let offset = plane.offset?;
            let length = plane.row_stride.checked_mul(plane.rows)?;
            Some(end.max(offset.checked_add(length)?))
        })
        .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    if bytes_used < required {
        return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
            required,
            actual: bytes_used,
        });
    }

    let bytes: Arc<[u8]> = Arc::from(payload[..bytes_used].to_vec());
    metrics
        .owned_cpu_copy_bytes
        .fetch_add(bytes_used as u64, Ordering::Relaxed);
    let timestamp_ns = if metadata.flags.contains(BufferFlags::TIMESTAMP_MONOTONIC)
        && metadata.timestamp.sec >= 0
        && metadata.timestamp.usec >= 0
    {
        metrics
            .driver_monotonic_timestamps
            .fetch_add(1, Ordering::Relaxed);
        ((metadata.timestamp.sec as u128 * 1_000_000_000)
            + (metadata.timestamp.usec as u128 * 1_000))
            .min(u64::MAX as u128) as u64
    } else {
        metrics.fallback_timestamps.fetch_add(1, Ordering::Relaxed);
        stream_started.elapsed().as_nanos().min(u64::MAX as u128) as u64
    };
    let frame = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: u64::from(metadata.sequence),
            timestamp_ns,
            format: format.clone(),
        },
        bytes,
    )
    .map_err(LinuxV4l2CaptureError::InvalidFrameFormat)?;
    Ok(frame)
}

fn enqueue_frame(frames: &VideoFrameQueue, metrics: &CaptureStats, frame: VideoFrame) {
    metrics.frames_received.fetch_add(1, Ordering::Relaxed);
    let _ = frames.push_latest(frame);
}

fn map_io_error(operation: &'static str, error: io::Error) -> LinuxV4l2CaptureError {
    let class = classify_linux_v4l2_failure(error.kind(), error.raw_os_error());
    let reason = error.to_string();
    match class {
        LinuxV4l2FailureClass::PermissionDenied => {
            LinuxV4l2CaptureError::PermissionDenied { operation, reason }
        }
        LinuxV4l2FailureClass::Busy => LinuxV4l2CaptureError::DeviceBusy { operation, reason },
        LinuxV4l2FailureClass::Disconnected => {
            LinuxV4l2CaptureError::DeviceDisconnected { operation, reason }
        }
        LinuxV4l2FailureClass::Unsupported => {
            LinuxV4l2CaptureError::UnsupportedOperation { operation, reason }
        }
        LinuxV4l2FailureClass::Other if error.kind() == io::ErrorKind::TimedOut => {
            LinuxV4l2CaptureError::Timeout
        }
        LinuxV4l2FailureClass::Other => LinuxV4l2CaptureError::Io { operation, reason },
    }
}
