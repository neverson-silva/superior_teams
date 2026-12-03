//! Single-planar V4L2 camera streaming.
//!
//! V4L2 MMAP buffers remain leased from the driver until the last native frame
//! reference drops. DMA-BUF export/import and a GPU path are separate gates.

use std::{
    cell::UnsafeCell,
    io, mem,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_queue::ArrayQueue;

use superiorteams_media_core::{
    frame::{
        Colorimetry, NativeFrameResource, NativeResourceKind, PixelFormat, VideoFormat, VideoFrame,
        VideoFrameError, VideoFrameMetadata, VideoPlaneLayout,
    },
    video_queue::{VideoFrameQueue, VideoFrameQueueError, VideoFrameQueueMetrics},
};
use v4l::{
    Device,
    buffer::{Flags as BufferFlags, Type},
    capability::Flags as DeviceFlags,
    format::{Format, FourCC},
    memory::Memory,
    v4l_sys::{v4l2_buffer, v4l2_exportbuffer, v4l2_requestbuffers},
    v4l2,
    video::Capture as _,
};

const MMAP_BUFFER_COUNT: u32 = 8;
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

/// Active V4L2 capture. Frames retain their dequeued MMAP buffer until the
/// final `VideoFrame` lease is released.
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
            native_frames: self.metrics.native_frames.load(Ordering::Relaxed),
            cpu_mapped_frames: self.metrics.cpu_mapped_frames.load(Ordering::Relaxed),
            cpu_mapped_bytes: self.metrics.cpu_mapped_bytes.load(Ordering::Relaxed),
            native_buffers_held: self.metrics.native_buffers_held.load(Ordering::Relaxed),
            native_buffers_released: self.metrics.native_buffers_released.load(Ordering::Relaxed),
            mmap_buffer_count: self.metrics.mmap_buffers.load(Ordering::Relaxed) as usize,
            dmabuf_exported_buffers: self.metrics.dmabuf_exported_buffers.load(Ordering::Relaxed),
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
    /// Bytes copied from V4L2 MMAP frames into owned CPU frame storage. This
    /// path keeps the value at zero and exposes buffers through native leases.
    pub owned_cpu_copy_bytes: u64,
    pub driver_monotonic_timestamps: u64,
    pub fallback_timestamps: u64,
    /// Frames backed by retained V4L2 MMAP buffers; this does not prove that
    /// the kernel or device performed no internal transfer.
    pub native_frames: u64,
    /// CPU-addressable bytes exposed through native MMAP leases without import.
    pub cpu_mapped_frames: u64,
    pub cpu_mapped_bytes: u64,
    pub native_buffers_held: u64,
    pub native_buffers_released: u64,
    pub mmap_buffer_count: usize,
    pub dmabuf_exported_buffers: u64,
    pub queue: VideoFrameQueueMetrics,
}

#[derive(Default)]
struct CaptureStats {
    frames_received: AtomicU64,
    frames_rejected: AtomicU64,
    owned_cpu_copy_bytes: AtomicU64,
    driver_monotonic_timestamps: AtomicU64,
    fallback_timestamps: AtomicU64,
    native_frames: AtomicU64,
    cpu_mapped_frames: AtomicU64,
    cpu_mapped_bytes: AtomicU64,
    native_buffers_held: AtomicU64,
    native_buffers_released: AtomicU64,
    mmap_buffers: AtomicU64,
    dmabuf_exported_buffers: AtomicU64,
}

struct V4l2BufferPoolOwner {
    handle: Arc<v4l::device::Handle>,
}

impl Drop for V4l2BufferPoolOwner {
    fn drop(&mut self) {
        let mut request = v4l2_requestbuffers {
            count: 0,
            type_: Type::VideoCapture as u32,
            memory: Memory::Mmap as u32,
            ..unsafe { mem::zeroed() }
        };
        // SAFETY: the handle is alive and this pool owns the driver's MMAP
        // allocation. REQBUFS(0) runs after its final frame lease is dropped.
        let _ = unsafe {
            v4l2::ioctl(
                self.handle.fd(),
                v4l2::vidioc::VIDIOC_REQBUFS,
                &mut request as *mut _ as *mut std::ffi::c_void,
            )
        };
    }
}

struct V4l2MappedBuffer {
    address: usize,
    length: usize,
    dma_buf_fd: Option<OwnedFd>,
    _handle: Arc<v4l::device::Handle>,
}

impl Drop for V4l2MappedBuffer {
    fn drop(&mut self) {
        // SAFETY: address/length are the mapping returned for this buffer.
        let _ = unsafe { v4l2::munmap(self.address as *mut std::ffi::c_void, self.length) };
    }
}

struct V4l2StreamingGuard {
    handle: Arc<v4l::device::Handle>,
    active: bool,
}

impl V4l2StreamingGuard {
    fn stop(&mut self) -> Result<(), LinuxV4l2CaptureError> {
        if !self.active {
            return Ok(());
        }
        let mut stream_type = Type::VideoCapture as u32;
        // SAFETY: STREAMOFF is valid for the active capture stream.
        unsafe {
            v4l2::ioctl(
                self.handle.fd(),
                v4l2::vidioc::VIDIOC_STREAMOFF,
                &mut stream_type as *mut _ as *mut std::ffi::c_void,
            )
        }
        .map_err(|error| map_io_error("MMAP stream stop", error))?;
        self.active = false;
        Ok(())
    }
}

impl Drop for V4l2StreamingGuard {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Clone, Copy, Default)]
struct V4l2PlaneView {
    address: usize,
    length: usize,
    row_stride: usize,
    rows: usize,
    dma_buf: Option<super::screencast::NativeDmaBufPlaneDescriptor>,
}

#[derive(Clone, Copy, Default)]
struct V4l2FrameView {
    planes: [V4l2PlaneView; 2],
    plane_count: usize,
}

pub struct LinuxV4l2NativeVideoFrame {
    index: usize,
    mapping: V4l2MappedBuffer,
    _pool: Arc<V4l2BufferPoolOwner>,
    view: UnsafeCell<V4l2FrameView>,
    leases: std::sync::atomic::AtomicUsize,
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding: Arc<std::sync::atomic::AtomicUsize>,
    stats: Arc<CaptureStats>,
}

// SAFETY: the mapping is shareable; the worker updates `view` only after DQBUF
// and only when the per-frame lease count is zero.
unsafe impl Send for LinuxV4l2NativeVideoFrame {}
// SAFETY: consumers may read immutable mapped bytes while a VideoFrame lease
// is alive; the driver cannot reuse this buffer until the lease is released.
unsafe impl Sync for LinuxV4l2NativeVideoFrame {}

impl LinuxV4l2NativeVideoFrame {
    pub fn plane_bytes(&self, index: usize) -> Option<&[u8]> {
        // SAFETY: a VideoFrame lease prevents the driver from reusing this
        // buffer and the worker updates the view only with zero leases.
        let view = unsafe { *self.view.get() };
        let plane = *view
            .planes
            .get(index)
            .filter(|_| index < view.plane_count)?;
        Some(unsafe { std::slice::from_raw_parts(plane.address as *const u8, plane.length) })
    }

    pub fn plane_count(&self) -> usize {
        unsafe { (*self.view.get()).plane_count }
    }

    pub fn dma_buf_plane(
        &self,
        index: usize,
    ) -> Option<super::screencast::LinuxDmaBufPlaneDescriptor<'_>> {
        let view = unsafe { &*self.view.get() };
        view.planes
            .get(index)
            .filter(|_| index < view.plane_count)
            .and_then(|plane| plane.dma_buf.as_ref())
            .map(|native| super::screencast::LinuxDmaBufPlaneDescriptor { native })
    }

    pub fn plane_row_stride(&self, index: usize) -> Option<usize> {
        let view = unsafe { *self.view.get() };
        view.planes
            .get(index)
            .filter(|_| index < view.plane_count)
            .map(|plane| plane.row_stride)
    }

    pub fn plane_rows(&self, index: usize) -> Option<usize> {
        let view = unsafe { *self.view.get() };
        view.planes
            .get(index)
            .filter(|_| index < view.plane_count)
            .map(|plane| plane.rows)
    }

    unsafe fn update(&self, view: V4l2FrameView) {
        // SAFETY: caller owns this DQBUF index and guarantees zero frame leases.
        unsafe { *self.view.get() = view };
    }
}

impl NativeFrameResource for LinuxV4l2NativeVideoFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::Opaque
    }

    fn device_identity(&self) -> Option<&str> {
        None
    }

    fn debug_label(&self) -> &str {
        "V4L2 mapped capture buffer"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn retain_lease(&self) {
        if self.leases.fetch_add(1, Ordering::AcqRel) == 0 {
            self.outstanding.fetch_add(1, Ordering::AcqRel);
            self.stats
                .native_buffers_held
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    fn release_lease(&self) {
        if self.leases.fetch_sub(1, Ordering::AcqRel) == 1
            && self.release_queue.push(self.index).is_err()
        {
            // Queue capacity equals the maximum buffer count; overflow would
            // mean an ownership invariant was violated. Keep the buffer out
            // of circulation rather than reusing memory still referenced.
        }
    }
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
    let release_queue = Arc::new(ArrayQueue::new(MMAP_BUFFER_COUNT as usize * 2));
    let outstanding = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (_pool_owner, buffers) = match create_mmap_buffers(
        &device,
        Arc::clone(&release_queue),
        Arc::clone(&outstanding),
        Arc::clone(&metrics),
    ) {
        Ok(buffers) => buffers,
        Err(error) => {
            let _ = ready_sender.send(Err(error.clone()));
            return Err(error);
        }
    };
    let stream_started = Instant::now();
    let handle = device.handle();
    for index in 0..buffers.len() {
        queue_v4l2_buffer(handle.fd(), index)?;
    }
    let mut stream_type = Type::VideoCapture as u32;
    // SAFETY: the device is open and all allocated capture buffers are queued.
    unsafe {
        v4l2::ioctl(
            handle.fd(),
            v4l2::vidioc::VIDIOC_STREAMON,
            &mut stream_type as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("MMAP stream start", error))?;
    let mut stream_guard = V4l2StreamingGuard {
        handle: Arc::clone(&handle),
        active: true,
    };
    if ready_sender.send(Ok(video_format.clone())).is_err() {
        stream_guard.stop()?;
        return Ok(());
    }

    let mut native_format = video_format.clone();
    for plane in &mut native_format.planes {
        plane.offset = None;
    }
    loop {
        while let Some(index) = release_queue.pop() {
            if stream_guard.active {
                queue_v4l2_buffer(handle.fd(), index)?;
                outstanding.fetch_sub(1, Ordering::AcqRel);
                metrics
                    .native_buffers_released
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
        match stop_receiver.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => {
                stream_guard.stop()?;
                return Ok(());
            }
            Err(TryRecvError::Empty) => {}
        }
        match handle.poll(
            libc::POLLIN,
            DEQUEUE_TIMEOUT.as_millis().try_into().unwrap_or(i32::MAX),
        ) {
            Ok(0) => continue,
            Ok(_) => {}
            Err(error) => return Err(map_io_error("frame readiness poll", error)),
        }
        let mut raw = v4l2_buffer {
            type_: Type::VideoCapture as u32,
            memory: Memory::Mmap as u32,
            ..unsafe { mem::zeroed() }
        };
        // SAFETY: raw has the required V4L2 buffer type and memory fields.
        if let Err(error) = unsafe {
            v4l2::ioctl(
                handle.fd(),
                v4l2::vidioc::VIDIOC_DQBUF,
                &mut raw as *mut _ as *mut std::ffi::c_void,
            )
        } {
            if error.raw_os_error() == Some(libc::EAGAIN) {
                continue;
            }
            return Err(map_io_error("frame dequeue", error));
        }
        let index = raw.index as usize;
        let Some(buffer) = buffers.get(index) else {
            return Err(LinuxV4l2CaptureError::Io {
                operation: "frame dequeue",
                reason: format!("driver returned an out-of-range MMAP index {index}"),
            });
        };
        match native_v4l2_frame(
            raw,
            buffer,
            &video_format,
            &native_format,
            stream_started,
            &metrics,
        ) {
            Ok(frame) => {
                enqueue_frame(&frames, &metrics, frame);
            }
            Err(LinuxV4l2CaptureError::CorruptDriverFrame)
            | Err(LinuxV4l2CaptureError::FrameBufferTruncated { .. })
            | Err(LinuxV4l2CaptureError::InvalidFrameFormat(_)) => {
                metrics.frames_rejected.fetch_add(1, Ordering::Relaxed);
                queue_v4l2_buffer(handle.fd(), index)?;
            }
            Err(error) => return Err(error),
        }
    }
}

fn create_mmap_buffers(
    device: &Device,
    release_queue: Arc<ArrayQueue<usize>>,
    outstanding: Arc<std::sync::atomic::AtomicUsize>,
    stats: Arc<CaptureStats>,
) -> Result<
    (
        Arc<V4l2BufferPoolOwner>,
        Vec<Arc<LinuxV4l2NativeVideoFrame>>,
    ),
    LinuxV4l2CaptureError,
> {
    let handle = device.handle();
    let mut request = v4l2_requestbuffers {
        count: MMAP_BUFFER_COUNT,
        type_: Type::VideoCapture as u32,
        memory: Memory::Mmap as u32,
        ..unsafe { mem::zeroed() }
    };
    // SAFETY: request is initialized with the negotiated single-planar capture type.
    unsafe {
        v4l2::ioctl(
            handle.fd(),
            v4l2::vidioc::VIDIOC_REQBUFS,
            &mut request as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("MMAP buffer allocation", error))?;
    if request.count < 2 {
        return Err(LinuxV4l2CaptureError::UnsupportedOperation {
            operation: "MMAP capture buffer allocation",
            reason: format!("driver returned only {} buffer(s)", request.count),
        });
    }
    stats
        .mmap_buffers
        .store(u64::from(request.count), Ordering::Relaxed);
    let pool = Arc::new(V4l2BufferPoolOwner {
        handle: Arc::clone(&handle),
    });
    let mut buffers = Vec::with_capacity(request.count as usize);
    for index in 0..request.count {
        let mut raw = v4l2_buffer {
            index,
            type_: Type::VideoCapture as u32,
            memory: Memory::Mmap as u32,
            ..unsafe { mem::zeroed() }
        };
        // SAFETY: raw identifies one of the buffers allocated by REQBUFS.
        unsafe {
            v4l2::ioctl(
                handle.fd(),
                v4l2::vidioc::VIDIOC_QUERYBUF,
                &mut raw as *mut _ as *mut std::ffi::c_void,
            )
        }
        .map_err(|error| map_io_error("MMAP buffer query", error))?;
        let length = raw.length as usize;
        if length == 0 {
            return Err(LinuxV4l2CaptureError::FrameLayoutOverflow);
        }
        // SAFETY: QUERYBUF supplied this buffer's mmap offset and length.
        let address = unsafe {
            v4l2::mmap(
                ptr::null_mut(),
                length,
                libc::PROT_READ,
                libc::MAP_SHARED,
                handle.fd(),
                raw.m.offset as libc::off_t,
            )
        }
        .map_err(|error| map_io_error("MMAP buffer mapping", error))?;
        if address == libc::MAP_FAILED {
            return Err(map_io_error(
                "MMAP buffer mapping",
                io::Error::last_os_error(),
            ));
        }
        buffers.push(Arc::new(LinuxV4l2NativeVideoFrame {
            index: index as usize,
            mapping: V4l2MappedBuffer {
                address: address as usize,
                length,
                dma_buf_fd: export_v4l2_dmabuf(&handle, index).inspect(|_| {
                    stats
                        .dmabuf_exported_buffers
                        .fetch_add(1, Ordering::Relaxed);
                }),
                _handle: Arc::clone(&handle),
            },
            _pool: Arc::clone(&pool),
            view: UnsafeCell::new(V4l2FrameView::default()),
            leases: std::sync::atomic::AtomicUsize::new(0),
            release_queue: Arc::clone(&release_queue),
            outstanding: Arc::clone(&outstanding),
            stats: Arc::clone(&stats),
        }));
    }
    Ok((pool, buffers))
}

fn queue_v4l2_buffer(fd: i32, index: usize) -> Result<(), LinuxV4l2CaptureError> {
    let mut raw = v4l2_buffer {
        index: u32::try_from(index).map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?,
        type_: Type::VideoCapture as u32,
        memory: Memory::Mmap as u32,
        ..unsafe { mem::zeroed() }
    };
    // SAFETY: index is a buffer allocated by this stream and not currently queued.
    unsafe {
        v4l2::ioctl(
            fd,
            v4l2::vidioc::VIDIOC_QBUF,
            &mut raw as *mut _ as *mut std::ffi::c_void,
        )
    }
    .map_err(|error| map_io_error("MMAP buffer queue", error))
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

fn native_v4l2_frame(
    metadata: v4l2_buffer,
    buffer: &Arc<LinuxV4l2NativeVideoFrame>,
    mapped_format: &VideoFormat,
    frame_format: &VideoFormat,
    stream_started: Instant,
    metrics: &CaptureStats,
) -> Result<VideoFrame, LinuxV4l2CaptureError> {
    if BufferFlags::from(metadata.flags).contains(BufferFlags::ERROR) {
        return Err(LinuxV4l2CaptureError::CorruptDriverFrame);
    }

    let bytes_used = usize::try_from(metadata.bytesused)
        .map_err(|_| LinuxV4l2CaptureError::FrameLayoutOverflow)?;
    if bytes_used > buffer.mapping.length {
        return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
            required: bytes_used,
            actual: buffer.mapping.length,
        });
    }
    let required = mapped_format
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
    let mut planes = [V4l2PlaneView::default(); 2];
    for (index, layout) in mapped_format.planes.iter().enumerate() {
        let offset = layout
            .offset
            .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        let length = layout
            .row_stride
            .checked_mul(layout.rows)
            .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        let end = offset
            .checked_add(length)
            .ok_or(LinuxV4l2CaptureError::FrameLayoutOverflow)?;
        if end > bytes_used {
            return Err(LinuxV4l2CaptureError::FrameBufferTruncated {
                required: end,
                actual: bytes_used,
            });
        }
        planes[index] = V4l2PlaneView {
            address: buffer.mapping.address + offset,
            length,
            row_stride: layout.row_stride,
            rows: layout.rows,
            dma_buf: buffer.mapping.dma_buf_fd.as_ref().map(|fd| {
                super::screencast::NativeDmaBufPlaneDescriptor {
                    fd: fd.as_raw_fd(),
                    offset,
                    row_stride: layout.row_stride,
                    size: length,
                    modifier: 0,
                }
            }),
        };
    }
    // A dequeued buffer has no outstanding frame leases; it was re-queued
    // only after the prior VideoFrame clone set released its final lease.
    unsafe {
        buffer.update(V4l2FrameView {
            planes,
            plane_count: mapped_format.planes.len(),
        })
    };
    let flags = BufferFlags::from(metadata.flags);
    let timestamp = v4l::timestamp::Timestamp::from(metadata.timestamp);
    let timestamp_ns = if flags.contains(BufferFlags::TIMESTAMP_MONOTONIC)
        && timestamp.sec >= 0
        && timestamp.usec >= 0
    {
        metrics
            .driver_monotonic_timestamps
            .fetch_add(1, Ordering::Relaxed);
        ((timestamp.sec as u128 * 1_000_000_000) + (timestamp.usec as u128 * 1_000))
            .min(u64::MAX as u128) as u64
    } else {
        metrics.fallback_timestamps.fetch_add(1, Ordering::Relaxed);
        stream_started.elapsed().as_nanos().min(u64::MAX as u128) as u64
    };
    let resource: Arc<dyn NativeFrameResource> = buffer.clone();
    let frame = VideoFrame::from_native(
        VideoFrameMetadata {
            sequence: u64::from(metadata.sequence),
            timestamp_ns,
            format: frame_format.clone(),
        },
        resource,
    )
    .map_err(LinuxV4l2CaptureError::InvalidFrameFormat)?;
    metrics.native_frames.fetch_add(1, Ordering::Relaxed);
    metrics.cpu_mapped_frames.fetch_add(1, Ordering::Relaxed);
    metrics
        .cpu_mapped_bytes
        .fetch_add(bytes_used as u64, Ordering::Relaxed);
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

fn export_v4l2_dmabuf(handle: &Arc<v4l::device::Handle>, index: u32) -> Option<OwnedFd> {
    let mut exported = v4l2_exportbuffer {
        type_: Type::VideoCapture as u32,
        index,
        plane: 0,
        flags: libc::O_CLOEXEC as u32,
        ..unsafe { mem::zeroed() }
    };
    // SAFETY: the MMAP buffer was allocated for this capture handle/index.
    unsafe {
        v4l2::ioctl(
            handle.fd(),
            v4l2::vidioc::VIDIOC_EXPBUF,
            &mut exported as *mut _ as *mut std::ffi::c_void,
        )
    }
    .ok()?;
    (exported.fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(exported.fd) })
}
